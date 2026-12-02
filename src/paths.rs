use axum::http::StatusCode;
use percent_encoding::percent_decode_str;
use std::borrow::Cow;

pub fn decode(raw: &str) -> Result<Cow<'_, str>, StatusCode> {
    if raw.len() > 8192 {
        return Err(StatusCode::URI_TOO_LONG);
    }
    if !raw.starts_with('/') || raw.contains("//") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let b = raw.as_bytes();
    let mut i = 0;
    let mut has_pct = false;
    while i < b.len() {
        if b[i] == b'%' {
            has_pct = true;
            if i + 2 >= b.len() {
                return Err(StatusCode::BAD_REQUEST);
            }
            let hi = (b[i + 1] as char)
                .to_digit(16)
                .ok_or(StatusCode::BAD_REQUEST)?;
            let lo = (b[i + 2] as char)
                .to_digit(16)
                .ok_or(StatusCode::BAD_REQUEST)?;
            if matches!((hi * 16 + lo) as u8, b'/' | b'\\' | b'%') {
                return Err(StatusCode::BAD_REQUEST);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    let path = if has_pct {
        percent_decode_str(raw)
            .decode_utf8()
            .map_err(|_| StatusCode::BAD_REQUEST)?
    } else {
        Cow::Borrowed(raw)
    };
    if path.split('/').any(|s| !s.is_empty() && !public_segment(s)) {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(path)
}

fn is_dos_device(s: &str) -> bool {
    let name = s.split('.').next().unwrap_or(s);
    matches!(
        name.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn is_bidi(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub fn public_segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with(['.', ' ', '~'])
        && !s.contains(['/', '\\', ':', '%', '#', '?'])
        && !s.chars().any(|c| c.is_control() || is_bidi(c))
        && !is_dos_device(s)
}
fn ext(s: &str) -> &str {
    s.rsplit_once('.').map(|v| v.1).unwrap_or("")
}
pub fn is_php(s: &str) -> bool {
    ext(s).eq_ignore_ascii_case("php")
}
pub fn reserved_script(s: &str) -> bool {
    s.split('/').flat_map(|p| p.split('.').skip(1)).any(|p| {
        [
            "php", "phtml", "phps", "phar", "inc", "php3", "php4", "php5", "php7", "php8",
            "pht", "phpt", "cgi", "sh", "bash", "env", "htaccess", "htpasswd", "pl", "py", "rb",
            "jsp", "asp", "aspx",
        ]
        .iter()
        .any(|e| p.eq_ignore_ascii_case(e))
    })
}
pub fn mime(name: &str) -> Option<&'static str> {
    if reserved_script(name) {
        return None;
    }
    let ext = ext(name).to_ascii_lowercase();
    Some(match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "avif" => "image/avif",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "png" | "gif" | "jpg" | "jpeg" | "ico" | "svg" | "bmp" | "apng" | "mp3" | "mp4" | "m4a"
        | "ogg" | "opus" | "wav" | "webm" | "pdf" | "xml" | "csv" | "ttf" | "otf" | "vtt"
        | "zip" | "bin" => mime_guess::from_ext(&ext)
            .first_raw()
            .unwrap_or("application/octet-stream"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_namespace() {
        assert_eq!(decode("/a%20b/app.mjs").unwrap(), "/a b/app.mjs");
        for p in [
            "/.env",
            "/a/%2e%2e/b",
            "/a%2fb",
            "/%00",
            "/%zz",
            "/%",
            "//x",
            "/a%5cb",
            "/a%252fb",
            "/a:b",
        ] {
            assert!(decode(p).is_err(), "{p}");
        }
    }
    #[test]
    fn source_is_not_an_asset() {
        for n in [
            "x.PHP",
            "test.php.txt",
            "x.phtml",
            "backup.php~",
            "key.pem",
            "server.cjs",
        ] {
            assert!(mime(n).is_none());
        }
        assert_eq!(mime("mod.WASM"), Some("application/wasm"));
    }
}
