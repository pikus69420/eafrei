use crate::{
    assets::{self, Asset, Catalog, Found},
    config::Config,
    htaccess::Rules,
    limit::Limiter,
    paths, php, proxy,
};
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, Request, State},
    http::{header as h, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Extension, Router,
};
use flate2::{write::GzEncoder, Compression};
use http_body::Body as HttpBody;
use std::io::Write;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, AtomicUsize}, Arc, Weak},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub struct Link {
    pub addr: SocketAddr,
    pub tls: bool,
}
impl Link {
    pub fn scheme(self) -> &'static str {
        if self.tls {
            "https"
        } else {
            "http"
        }
    }
}
pub struct Snapshot {
    pub cfg: Config,
    pub catalog: Catalog,
    rules: Rules,
    pub php_slots: Arc<Semaphore>,
    pub upstream_health: Arc<Vec<AtomicBool>>,
    health_cancel: CancellationToken,
}
impl Snapshot {
    pub fn load(path: &Path) -> Result<Self> {
        let cfg = Config::load(path)?;
        let catalog = Catalog::build(&cfg).context("index document root")?;
        let rules = Rules::load(&catalog.root, cfg.web.enable_htaccess)?;
        let php_slots = Arc::new(Semaphore::new(cfg.php.max_concurrency));
        let upstream_health = Arc::new((0..cfg.load_balancer.upstreams.len()).map(|_| AtomicBool::new(true)).collect());
        Ok(Self {
            cfg,
            catalog,
            rules,
            php_slots,
            upstream_health,
            health_cancel: CancellationToken::new(),
        })
    }
}
impl Drop for Snapshot {
    fn drop(&mut self) { self.health_cancel.cancel(); }
}
fn start_health_checks(client: reqwest::Client, snapshot: Arc<Snapshot>) {
    let cfg = &snapshot.cfg.load_balancer;
    if !snapshot.cfg.web.enable_load_balancer || cfg.health_check_path.is_empty() {
        return;
    }
    let weak: Weak<Snapshot> = Arc::downgrade(&snapshot);
    let cancel = snapshot.health_cancel.clone();
    let path = cfg.health_check_path.clone();
    let interval = Duration::from_secs(cfg.health_check_interval_secs);
    let timeout = Duration::from_secs(cfg.timeout_secs);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.tick().await;
        loop {
            tokio::select! { _ = cancel.cancelled() => break, _ = ticker.tick() => {} }
            let Some(snapshot) = weak.upgrade() else { break };
            for (index, origin) in snapshot.cfg.load_balancer.upstreams.iter().enumerate() {
                let url = format!("{}{}", origin, path);
                let healthy = tokio::select! {
                    _ = cancel.cancelled() => return,
                    result = client.get(url).timeout(timeout).send() => result.is_ok_and(|r| r.status().is_success()),
                };
                if let Some(state) = snapshot.upstream_health.get(index) {
                    state.store(healthy, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    });
}
pub struct App {
    live: ArcSwap<Snapshot>,
    path: PathBuf,
    limiter: Limiter,
    admin_limiter: Limiter,
    rr: AtomicUsize,
    client: reqwest::Client,
    reload: Mutex<()>,
}
impl Drop for App {
    fn drop(&mut self) {
        self.live.load().health_cancel.cancel();
    }
}
impl App {
    pub fn new(path: PathBuf, site: Snapshot) -> Result<Arc<Self>> {
        let app = Arc::new(Self {
            live: ArcSwap::from_pointee(site),
            path,
            limiter: Limiter::default(),
            admin_limiter: Limiter::default(),
            rr: AtomicUsize::new(0),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(2)
                .pool_idle_timeout(Duration::from_secs(10))
                .connect_timeout(Duration::from_secs(5))
                .build()?,
            reload: Mutex::new(()),
        });
        start_health_checks(app.client.clone(), app.live.load_full());
        Ok(app)
    }
    pub fn router(self: &Arc<Self>, link: Link) -> Router {
        Router::new()
            .fallback(dispatch)
            .layer(Extension(link))
            .with_state(self.clone())
    }
    pub async fn reload(&self) -> std::result::Result<(), StatusCode> {
        let _guard = self.reload.try_lock().map_err(|_| StatusCode::CONFLICT)?;
        let path = self.path.clone();
        let next = tokio::task::spawn_blocking(move || Snapshot::load(&path))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map_err(|e| {
                eprintln!("reload rejected: {e:#}");
                StatusCode::UNPROCESSABLE_ENTITY
            })?;
        if !self.live.load().cfg.same_listeners(&next.cfg) {
            eprintln!("reload rejected: listener/TLS/mail settings require a restart");
            return Err(StatusCode::CONFLICT);
        }
        self.live.load().health_cancel.cancel();
        self.live.store(Arc::new(next));
        start_health_checks(self.client.clone(), self.live.load_full());
        Ok(())
    }
}
async fn dispatch(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(link): Extension<Link>,
    req: Request,
) -> Response {
    let started = Instant::now();
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let response = dispatch_inner(State(app), ConnectInfo(peer), Extension(link), req).await;
    let status = response.status();
    let line = format!("{} \"{} {}\" {} {}ms", peer.ip(), method, path, status.as_u16(), started.elapsed().as_millis());
    if status.is_client_error() || status.is_server_error() { eprintln!("[ERROR] {line}"); }
    else { println!("[ACCESS] {line}"); }
    response
}

async fn dispatch_inner(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(link): Extension<Link>,
    req: Request,
) -> Response {
    let accepts_gzip = req
        .headers()
        .get_all(h::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(accepts_gzip_encoding);
    if req.method() == Method::TRACE || req.method().as_str().eq_ignore_ascii_case("TRACK") {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(h::ALLOW, "GET, HEAD, POST, PUT, DELETE, OPTIONS, PATCH")],
        )
            .into_response();
    }
    if req.headers().get_all(h::HOST).iter().count() > 1 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(h) = req.headers().get(h::HOST) {
        let Ok(s) = h.to_str() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if s.contains('@') || s.parse::<axum::http::uri::Authority>().is_err() {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    let method = req.method().clone();
    let mut res = route(&app, peer, link, req).await;
    if (res.status().is_client_error() || res.status().is_server_error())
        && method != Method::HEAD
        && res.body().size_hint().exact() == Some(0)
    {
        let site = app.live.load_full();
        let code = res.status().as_u16().to_string();
        let message = res.status().canonical_reason().unwrap_or("Error");
        let custom = if site.cfg.web.error_page.is_empty() {
            None
        } else {
            let configured = &site.cfg.web.error_page;
            let path = if configured.starts_with('/') {
                configured.clone()
            } else {
                format!("/{configured}")
            };
            match site.catalog.lookup(&path) {
                Found::File(_, Asset::Memory { data, .. }) => {
                    std::str::from_utf8(data).ok().map(str::to_owned)
                }
                _ => None,
            }
        };
        let html = custom.map_or_else(
            || default_error_html(&code, message),
            |template| template.replace("{{code}}", &code).replace("{{message}}", message),
        );
        let length = html.len().to_string();
        *res.body_mut() = Body::from(html);
        let headers = res.headers_mut();
        headers.insert(h::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
        if let Ok(length) = HeaderValue::from_str(&length) {
            headers.insert(h::CONTENT_LENGTH, length);
        }
    }
    if accepts_gzip && app.live.load().cfg.web.enable_compression {
        compress_response(&mut res).await;
    }
    let hdr = res.headers_mut();
    hdr.insert(
        h::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    hdr.insert(h::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    hdr.insert(
        h::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    hdr.insert(
        HeaderName::from_static("x-xss-protection"),
        HeaderValue::from_static("0"),
    );
    hdr.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    hdr.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    hdr.insert(
        HeaderName::from_static("x-permitted-cross-domain-policies"),
        HeaderValue::from_static("none"),
    );
    hdr.insert(
        HeaderName::from_static("origin-agent-cluster"),
        HeaderValue::from_static("?1"),
    );
    hdr.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-site"),
    );
    if link.tls {
        hdr.insert(
            h::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    res
}

fn default_error_html(code: &str, message: &str) -> String {
    format!("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t<title>eafrei</title>\n</head>\n<body>\n\t<h1 style=\"text-align: left;\"><span style=\"color: red;\">{code}</span></h1>\n\t<h2 style=\"text-align: left;\">{message}</h2>\n\t<h3 style=\"text-align: left;\">If you're a visitor, please contact the website administrator.</h3>\n\t<h3 style=\"text-align: left;\">If you're an administrator, take action immediately.</h3>\n\t<p style=\"text-align: left;\">eafrei</p>\n</body>\n</html>")
}

fn accepts_gzip_encoding(encoding: &str) -> bool {
    let mut parts = encoding.trim().split(';');
    if !parts
        .next()
        .is_some_and(|name| name.trim().eq_ignore_ascii_case("gzip"))
    {
        return false;
    }
    !parts.any(|parameter| {
        let Some((name, value)) = parameter.trim().split_once('=') else {
            return false;
        };
        name.trim().eq_ignore_ascii_case("q")
            && value
                .trim()
                .parse::<f32>()
                .is_ok_and(|quality| quality <= 0.0)
    })
}

async fn compress_response(res: &mut Response) {
    const MIN_SIZE: u64 = 256;
    const MAX_SIZE: u64 = 1_048_576;

    if !(res.status() == StatusCode::OK || res.status().is_client_error() || res.status().is_server_error())
        || res.headers().contains_key(h::CONTENT_ENCODING)
    {
        return;
    }
    let Some(content_type) = res
        .headers()
        .get(h::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return;
    };
    let media_type = content_type.split(';').next().unwrap_or_default().trim();
    let compressible = media_type.starts_with("text/")
        || matches!(
            media_type.to_ascii_lowercase().as_str(),
            "application/javascript" | "application/json" | "application/xml" | "image/svg+xml"
        );
    if !compressible {
        return;
    }
    let Some(size) = res.body().size_hint().exact() else {
        return;
    };
    if !(MIN_SIZE..=MAX_SIZE).contains(&size) {
        return;
    }
    let body = std::mem::replace(res.body_mut(), Body::empty());
    let Ok(bytes) = to_bytes(body, MAX_SIZE as usize).await else {
        return;
    };
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(&bytes).is_err() {
        *res.body_mut() = Body::from(bytes);
        return;
    }
    let Ok(compressed) = encoder.finish() else {
        *res.body_mut() = Body::from(bytes);
        return;
    };
    let compressed_len = compressed.len();
    *res.body_mut() = Body::from(compressed);
    let headers = res.headers_mut();
    if let Ok(length) = HeaderValue::from_str(&compressed_len.to_string()) {
        headers.insert(h::CONTENT_LENGTH, length);
    }
    headers.insert(h::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    let vary = headers
        .get_all(h::VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .collect::<Vec<_>>();
    if !vary
        .iter()
        .any(|value| value.eq_ignore_ascii_case("accept-encoding"))
    {
        let value = if vary.is_empty() {
            "Accept-Encoding".to_owned()
        } else {
            format!("{}, Accept-Encoding", vary.join(", "))
        };
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert(h::VARY, value);
        }
    }
}

#[cfg(test)]
mod compression_tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[tokio::test]
    async fn gzip_compresses_body_and_appends_vary() {
        let body = "hello compression ".repeat(32);
        let original = body.clone();
        let mut response = Response::builder()
            .status(StatusCode::OK)
            .header(h::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(h::VARY, "Origin")
            .body(Body::from(body))
            .expect("valid test response");

        compress_response(&mut response).await;

        assert_eq!(response.headers()[h::CONTENT_ENCODING], "gzip");
        assert_eq!(response.headers()[h::VARY], "Origin, Accept-Encoding");
        let compressed = to_bytes(response.into_body(), 1_048_576)
            .await
            .expect("compressed body");
        let mut decoder = GzDecoder::new(compressed.as_ref());
        let mut decoded = String::new();
        decoder
            .read_to_string(&mut decoded)
            .expect("valid gzip stream");
        assert_eq!(decoded, original);
    }
}

#[cfg(test)]
mod error_html_tests {
    use super::*;

    #[test]
    fn default_error_html_renders_status_and_message() {
        let expected = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t<title>eafrei</title>\n</head>\n<body>\n\t<h1 style=\"text-align: left;\"><span style=\"color: red;\">502</span></h1>\n\t<h2 style=\"text-align: left;\">Bad Gateway</h2>\n\t<h3 style=\"text-align: left;\">If you're a visitor, please contact the website administrator.</h3>\n\t<h3 style=\"text-align: left;\">If you're an administrator, take action immediately.</h3>\n\t<p style=\"text-align: left;\">eafrei</p>\n</body>\n</html>";
        assert_eq!(default_error_html("502", "Bad Gateway"), expected);

        let expected_not_found = expected
            .replace("502", "404")
            .replace("Bad Gateway", "Not Found");
        assert_eq!(default_error_html("404", "Not Found"), expected_not_found);
    }
}
async fn route(app: &App, peer: SocketAddr, link: Link, req: Request) -> Response {
    let site = app.live.load_full();
    if !app
        .limiter
        .allows(peer.ip(), site.cfg.security.rate_limit, Instant::now())
    {
        return (StatusCode::TOO_MANY_REQUESTS, [(h::RETRY_AFTER, "60")]).into_response();
    }
    let path = match paths::decode(req.uri().path()) {
        Ok(p) => p,
        Err(code) => return code.into_response(),
    };
    if site.rules.denied(peer.ip(), &path) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(location) = site.rules.redirect(&path) {
        return (
            StatusCode::MOVED_PERMANENTLY,
            [(h::LOCATION, location.clone())],
        )
            .into_response();
    }
    if path == "/admin/reload" {
        if !app.admin_limiter.allows(peer.ip(), 5, Instant::now()) {
            return (StatusCode::TOO_MANY_REQUESTS, [(h::RETRY_AFTER, "60")]).into_response();
        }
        let token = &site.cfg.security.reload_token;
        if token.is_empty() {
            return StatusCode::NOT_FOUND.into_response();
        }
        if req.method() != Method::POST {
            return (StatusCode::METHOD_NOT_ALLOWED, [(h::ALLOW, "POST")]).into_response();
        }
        let auth = req
            .headers()
            .get(h::AUTHORIZATION)
            .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "))
            .unwrap_or_default();
        if !bool::from(auth.ct_eq(token.as_bytes())) {
            return StatusCode::FORBIDDEN.into_response();
        }
        return match app.reload().await {
            Ok(()) => (
                StatusCode::OK,
                [(h::CACHE_CONTROL, "no-store")],
                "config reloaded\n",
            )
                .into_response(),
            Err(s) => s.into_response(),
        };
    }
    match site.catalog.lookup(&path) {
        Found::File(name, entry) => {
            if name != path && site.rules.denied(peer.ip(), name) {
                return StatusCode::FORBIDDEN.into_response();
            }
            if matches!(entry, Asset::Php) {
                php::serve(&site, name, peer, link, req).await
            } else {
                assets::serve(&site.catalog.root, name, entry, req.method(), req.headers()).await
            }
        }
        Found::Slash => {
            let mut to = format!("{}/", req.uri().path());
            if let Some(q) = req.uri().query() {
                to.push('?');
                to.push_str(q);
            }
            if let Ok(loc) = HeaderValue::try_from(to) {
                (StatusCode::PERMANENT_REDIRECT, [(h::LOCATION, loc)]).into_response()
            } else {
                StatusCode::BAD_REQUEST.into_response()
            }
        }
        Found::Missing if site.cfg.web.enable_load_balancer && !paths::reserved_script(&path) => {
            proxy::forward(
                &app.client,
                &app.rr,
                &site.cfg.load_balancer,
                peer,
                link,
                req,
                &site.upstream_health,
            )
            .await
        }
        Found::Missing => StatusCode::NOT_FOUND.into_response(),
    }
}
