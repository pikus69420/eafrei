# Configuration Reference

eafrei is configured using three TOML-formatted files located in `/etc/eafrei/` : `web.conf`, `php.conf`, and `mail.conf`.

> [!TIP]
> You can validate your configuration files before restarting or reloading the server by running `eafrei check`.

---

### 1. web.conf

Controls HTTP/HTTPS listeners, static file caching, `.htaccess` rules, reverse proxy / load balancing, and rate limiting. Both sectioned (`[web]`) and flat formats are supported.

`[web]`

|Key|Type|Default|Allowed Range / Constraints|Description|
|---|---|---|---|---|
|**`bind`**|IP Address|`"127.0.0.1"`|Valid IPv4 or IPv6|IP address to bind the web listener to (`"0.0.0.0"` for all interfaces).|
|**`port`**|Integer|`8080`|`1..=65535`, must differ from `tls_port`|TCP port for plain HTTP traffic.|
|**`tls_port`**|Integer|`0`|`0` (disabled) or `1..=65535`|TCP port for HTTPS traffic. Requires valid `tls_cert` and `tls_key` when non-zero.|
|**`tls_cert`**|Path|`"../certs/cert.pem"`|Must exist if `tls_port != 0`|Path to the PEM-encoded TLS certificate chain (resolved relative to config dir).|
|**`tls_key`**|Path|`"../certs/key.pem"`|Must exist if `tls_port != 0`|Path to the PEM-encoded private key (resolved relative to config dir).|
|**`static_dir`**|Path|`"../public"`|Must be an existing directory|Document root directory served by the web server.|
|**`default_page`**|String|`"index.html"`|Single valid public filename|Default index file served when requesting a directory (must be a known MIME type or `.php`).|
|**`error_page`**|String|`""`|Empty or URL path to an in-memory static asset|Optional HTML template for empty 4xx/5xx responses. Replace `{{code}}` and `{{message}}` with the status code and reason phrase. Applies immediately on configuration reload.|
|**`cache_bytes`**|Integer|`8388608` (8 MiB)|`0..=67108864` (max 64 MiB)|Total RAM budget allocated for in-memory static file caching.|
|**`cache_file_bytes`**|Integer|`32768` (32 KiB)|`0..=16777216` (max 16 MiB)|Maximum size of a single file eligible for RAM caching.|
|**`enable_htaccess`**|Boolean|`true`|`true` / `false`|Enables parsing `deny from` and `redirect` directives from root `.htaccess` (max 1 MiB).|
|**`enable_compression`**|Boolean|`true`|`true` / `false`|Enables gzip compression for eligible responses between 256 bytes and 1 MiB. Applies immediately on configuration reload.|
|**`enable_load_balancer`**|Boolean|`false`|`true` / `false`|Forwards unmatched (`404`) requests to backends in `[load_balancer]`. Requires at least one upstream.|

`[load_balancer]`

|Key|Type|Default|Allowed Range / Constraints|Description|
|---|---|---|---|---|
|**`upstreams`**|Array of Strings|`[]` (example: `["http://127.0.0.1:3000"]`)|Clean `http://` or `https://` origins only|Backend URLs balanced via lock-free Round-Robin. Credentials, paths, queries, and fragments are rejected.|
|**`timeout_secs`**|Integer|`30`|`1..=3600` seconds|Maximum time to wait for an upstream response before returning `504 Gateway Timeout`.|
|**`health_check_path`**|String|`""`|Empty to disable, otherwise an absolute path beginning with `/` and without query or fragment|Optional endpoint checked with HTTP GET on each upstream. Only 2xx responses mark a backend healthy.|
|**`health_check_interval_secs`**|Integer|`10`|`1..=3600` seconds|Interval between background upstream health checks.|

`[security]`

|Key|Type|Default|Allowed Range / Constraints|Description|
|---|---|---|---|---|
|**`rate_limit`**|Integer|`100`|`>= 0` requests/min|Maximum HTTP requests allowed per client IP per minute (`429 Too Many Requests`).|
|**`reload_token`**|String|`""`|Any string (empty disables endpoint)|Bearer token required for zero-downtime reloads via `POST /admin/reload` (rate-limited to 5 req/min).|

---

### 2. php.conf

Controls integration with an external `php-fpm` daemon over FastCGI.

`[php]`

|Key|Type|Default|Allowed Range / Constraints|Description|
|---|---|---|---|---|
|**`enabled`**|Boolean|`false`|`true` / `false`|Enables executing `.php` scripts via FastCGI.|
|**`endpoint`**|String|`"127.0.0.1:9000"`|Loopback `IP:port` or `unix:/abs/path`|Address of `php-fpm`. TCP endpoints must use a loopback IP (`127.0.0.1` / `::1`); Unix sockets require an absolute path.|
|**`max_body_bytes`**|Integer|`4194304` (4 MiB)|`0..=33554432` (max 32 MiB)|Maximum request payload size forwarded to PHP.|
|**`max_concurrency`**|Integer|`4`|`1..=32`|Maximum simultaneous PHP requests enforced by a semaphore to prevent OOM on low-RAM machines.|
|**`timeout_secs`**|Integer|`30`|`1..=600` seconds|Execution timeout for a single FastCGI request.|

---

### 3. mail.conf

Controls the built-in local SMTP inbox daemon.

`[mail]`

| Key             | Type       | Default                        | Allowed Range / Constraints                 | Description                                                                                      |
| --------------- | ---------- | ------------------------------ | ------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| **`enabled`**   | Boolean    | `false`                        | `true` / `false`                            | Enables the built-in SMTP server.                                                                |
| **`bind`**      | IP Address | `"127.0.0.1"`                  | Must be a loopback IP (`127.0.0.1` / `::1`) | IP address to bind the SMTP listener to (restricted to loopback to prevent open-relay exposure). |
| **`port`**      | Integer    | `2525` (`25` in sample config) | `1..=65535`                                 | TCP port for incoming local SMTP connections.                                                    |
| **`spool_dir`** | Path       | `"../var/mail"`                | Writable directory path                     | Directory where incoming messages and mailbox data are stored.                                   |

---

### Hot Reload vs. Restart Behavior

`eafrei` supports zero-downtime configuration reloads via `POST /admin/reload` or by sending `SIGHUP` to the running process:

- **Applied immediately without downtime:** `static_dir`, `default_page`, `error_page`, `cache_bytes`, `cache_file_bytes`, `enable_htaccess`, `enable_compression`, `.htaccess` rules, `enable_load_balancer`, `[load_balancer]`, `[security]`, and `[php]`.
- **Requires a full service restart:** Changes to `web.bind`, `web.port`, `web.tls_port`, `web.tls_cert`, `web.tls_key`, or any setting in `mail.conf`.
