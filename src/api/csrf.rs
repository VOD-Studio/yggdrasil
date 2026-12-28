//! CSRF 防护：对写请求校验 Origin（回退 Referer）必须等于本站。
//!
//! SameSite=Lax 只在顶级 GET 导航时自动带 cookie，对跨站 POST 不带 cookie，
//! 挡住了大部分经典 CSRF。但存在两个 Lax 覆盖不到的盲区：
//! 1. 登录 CSRF（攻击者诱导受害者登录攻击者账号，Lax 不阻止「设置」cookie）；
//! 2. 顶级 GET 导航时 Lax 会带 cookie，GET 下载类接口（数据导出）可被跨站触发。
//! 因此对所有写请求叠加 Origin 校验作为纵深防御；GET 下载类接口另挂
//! [`crate::api::csrf::same_origin_read_middleware`]。

use axum::http::{HeaderMap, Method, Request};

/// 判断请求是否需要 CSRF 校验：非简单方法（POST/PUT/PATCH/DELETE）需要。
fn is_write_method(method: &Method) -> bool {
    matches!(
        method,
        &Method::POST | &Method::PUT | &Method::PATCH | &Method::DELETE
    )
}

/// 启动时检查 `APP_BASE_URL`：未配置时回退比对 `Host` 头，反代若不锁定 Host 存在绕过风险。
pub fn warn_if_app_base_url_unset() {
    if app_base_url_is_set() {
        return;
    }
    tracing::warn!(
        "APP_BASE_URL 未设置。CSRF 校验将回退为比对请求来源与 Host 头的主机，\
         反向代理后若 Host 头可被客户端影响存在绕过风险。\
         生产环境应显式设置为站点完整 origin，如 https://your-domain.example。"
    );
}

/// `APP_BASE_URL` 是否已设置为非空值。纯函数，便于测试。
fn app_base_url_is_set() -> bool {
    std::env::var("APP_BASE_URL")
        .ok()
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

/// 从 `scheme://host[:port][/path][?query]` 提取标准化 origin：
/// 协议与主机统一小写，仅按协议匹配剥离默认端口（`http` 剥 `:80`，`https` 剥 `:443`）。
fn normalize_origin(input: &str) -> String {
    let (scheme, rest) = match input.split_once("://") {
        Some(pair) => pair,
        None => return input.to_string(),
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let stripped = match authority.rsplit_once(':') {
        Some((host, port))
            if (scheme_lower == "http" && port == "80")
                || (scheme_lower == "https" && port == "443") =>
        {
            host
        }
        _ => authority,
    };
    format!("{}://{}", scheme_lower, stripped.to_ascii_lowercase())
}

/// 从 `Host` 请求头取出 `host[:port]`，省略常见默认端口（80/443）。
fn normalize_authority(input: &str) -> &str {
    let authority = input.split(['/', '?', '#']).next().unwrap_or(input);
    match authority.rsplit_once(':') {
        Some((host, port)) if port == "80" || port == "443" => host,
        _ => authority,
    }
}

/// 从请求头解析来源站点（Origin 优先，回退 Referer）。
///
/// 返回标准化的 `scheme://host[:port]`。两者都缺失时返回 None（视为不可信）。
fn extract_origin(headers: &HeaderMap) -> Option<String> {
    if let Some(origin) = headers.get(axum::http::header::ORIGIN) {
        return origin.to_str().ok().map(normalize_origin);
    }
    headers
        .get(axum::http::header::REFERER)
        .and_then(|v| v.to_str().ok())
        .map(normalize_origin)
}

/// 本站来源的判定依据。
enum TrustedSource {
    /// 配置了 APP_BASE_URL：来源必须与它的 origin 完全相同（含协议）。
    Origin(String),
    /// 未配置：来源的 `host[:port]` 必须等于请求 `Host` 头，协议不限。
    /// 本地 http 开发无需配置即可使用，localhost 与 127.0.0.1 各自成立；
    /// 跨站请求的来源主机不同，照样被拒。
    Host(String),
}

/// 计算本站来源：优先「站点配置 → 安全」面板的 APP_BASE_URL（即时生效），
/// 否则取请求 Host 头。
///
/// 返回 None 表示无法确定本站来源；写请求在这种情况下会被拒绝，
/// 避免在来源头缺失时把 cookie-auth 请求当作可信请求。
async fn trusted_source(headers: &HeaderMap) -> Option<TrustedSource> {
    let base = crate::api::settings::runtime_security_settings()
        .await
        .app_base_url;
    if !base.is_empty() {
        return Some(TrustedSource::Origin(normalize_origin(&base)));
    }
    let host = headers.get(axum::http::header::HOST)?.to_str().ok()?;
    Some(TrustedSource::Host(normalize_authority(host).to_string()))
}

/// 判断写请求的来源是否可信。
///
/// cookie-auth 写请求必须同时拥有可确定的本站来源与来源头；
/// 任一缺失都拒绝，避免 `Origin`/`Referer` 被剥离时形成 CSRF fail-open。
fn origin_matches(trusted: Option<&TrustedSource>, incoming: Option<&str>) -> bool {
    match (trusted, incoming) {
        (Some(TrustedSource::Origin(origin)), Some(incoming)) => origin == incoming,
        (Some(TrustedSource::Host(host)), Some(incoming)) => incoming
            .strip_prefix("http://")
            .or_else(|| incoming.strip_prefix("https://"))
            .is_some_and(|authority| !host.is_empty() && authority.eq_ignore_ascii_case(host)),
        _ => false,
    }
}

/// 从 Fetch Metadata 判断请求是否由本站页面发起。
///
/// 浏览器的顶级 GET 导航（`window.open`、`<a href>`）不带 `Origin`，只能靠
/// `Sec-Fetch-Site`：仅 `same-origin` 可信；`same-site` 包含兄弟子域，`cross-site`
/// 是跨站，`none` 是地址栏/书签直开，本站 UI 不会产生，一律拒绝。
/// 返回 None 表示请求不带该头（旧浏览器或非浏览器客户端）。
fn fetch_site_is_same_origin(headers: &HeaderMap) -> Option<bool> {
    headers
        .get("sec-fetch-site")
        .map(|v| v.as_bytes() == b"same-origin")
}

fn forbidden() -> axum::response::Response {
    axum::response::Response::builder()
        .status(axum::http::StatusCode::FORBIDDEN)
        .body(axum::body::Body::empty())
        .expect("static forbidden response is always valid")
}

/// CSRF 校验中间件。
///
/// 对写方法校验请求来源等于本站；不匹配返回 403。GET/OPTIONS 等放行。
/// 拿不到本站 origin 或请求来源时拒绝写请求。
pub async fn csrf_middleware(
    req: Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if is_write_method(req.method()) {
        let headers = req.headers().clone();
        let trusted = trusted_source(&headers).await;
        let incoming = extract_origin(&headers);
        let ok = origin_matches(trusted.as_ref(), incoming.as_deref());
        if !ok {
            return forbidden();
        }
    }
    next.run(req).await
}

/// GET 下载类接口的同源校验中间件：拒绝跨站触发的顶级导航。
///
/// 优先看 `Sec-Fetch-Site`；不带该头时回退到与写请求相同的 Origin/Referer 校验，
/// 来源缺失同样拒绝。只挂在需要的路由上，不影响普通页面 GET。
pub async fn same_origin_read_middleware(
    req: Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let ok = match fetch_site_is_same_origin(req.headers()) {
        Some(same_origin) => same_origin,
        None => {
            let headers = req.headers().clone();
            let trusted = trusted_source(&headers).await;
            origin_matches(trusted.as_ref(), extract_origin(&headers).as_deref())
        }
    };
    if !ok {
        return forbidden();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, HeaderMap, HeaderValue, Method};

    #[test]
    fn is_write_method_recognizes_writes() {
        for m in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(is_write_method(&m));
        }
        for m in [Method::GET, Method::OPTIONS, Method::HEAD] {
            assert!(!is_write_method(&m));
        }
    }

    #[test]
    fn normalize_origin_cases() {
        for (input, expected) in [
            ("https://example.com/a/b?c=1", "https://example.com"),
            ("http://localhost:3000/x", "http://localhost:3000"),
            ("https://example.com:443/path", "https://example.com"),
            ("http://example.com:80/path", "http://example.com"),
            ("https://example.com:8443", "https://example.com:8443"),
            ("https://example.com", "https://example.com"),
            // 跨协议非默认端口不得误剥离。
            ("http://example.com:443/path", "http://example.com:443"),
            ("https://example.com:80/path", "https://example.com:80"),
            // 协议与主机大小写归一化。
            ("HTTPS://Example.COM:443?a=1", "https://example.com"),
        ] {
            assert_eq!(normalize_origin(input), expected, "{input}");
        }
    }

    #[test]
    fn extract_origin_cases() {
        for (hdr, expected) in [
            (
                Some((header::ORIGIN, "https://example.com")),
                Some("https://example.com"),
            ),
            (
                Some((header::REFERER, "https://example.com/posts/1")),
                Some("https://example.com"),
            ),
            (None, None),
        ] {
            let mut headers = HeaderMap::new();
            if let Some((name, val)) = hdr {
                headers.insert(name, HeaderValue::from_static(val));
            }
            assert_eq!(extract_origin(&headers).as_deref(), expected);
        }
    }

    #[test]
    fn origin_matches_cases() {
        let site = TrustedSource::Origin("https://example.com".to_string());
        for (trusted, incoming, expected) in [
            (Some(&site), Some("https://example.com"), true),
            (Some(&site), None, false),
            (None, Some("https://example.com"), false),
            (Some(&site), Some("https://evil.example"), false),
            (Some(&site), Some("http://example.com"), false),
        ] {
            assert_eq!(origin_matches(trusted, incoming), expected);
        }

        let host = TrustedSource::Host(normalize_authority("localhost:8080").to_string());
        for (incoming, expected) in [
            (Some("http://localhost:8080"), true),
            (Some("https://localhost:8080"), true),
            (Some("http://localhost:3000"), false),
            (Some("http://127.0.0.1:8080"), false),
            (Some("http://evil.localhost:8080"), false),
            (Some("null"), false),
            (None, false),
        ] {
            assert_eq!(
                origin_matches(Some(&host), incoming),
                expected,
                "{incoming:?}"
            );
        }

        let host_443 = TrustedSource::Host(normalize_authority("example.com:443").to_string());
        let incoming_443 = normalize_origin("https://example.com:443");
        assert!(origin_matches(Some(&host_443), Some(&incoming_443)));
        assert!(origin_matches(Some(&host_443), Some("https://example.com")));
    }

    #[test]
    fn fetch_site_trusts_only_same_origin() {
        for (value, expected) in [
            ("same-origin", true),
            ("same-site", false),
            ("cross-site", false),
            ("none", false),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("sec-fetch-site", HeaderValue::from_static(value));
            assert_eq!(
                fetch_site_is_same_origin(&headers),
                Some(expected),
                "{value}"
            );
        }
    }

    #[test]
    #[serial_test::serial]
    fn app_base_url_is_set_cases() {
        struct EnvGuard(Option<String>);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("APP_BASE_URL", v),
                    None => std::env::remove_var("APP_BASE_URL"),
                }
            }
        }
        let _guard = EnvGuard(std::env::var("APP_BASE_URL").ok());
        for (value, expected) in [
            (None, false),
            (Some(""), false),
            (Some("   \t  "), false),
            (Some("https://example.com"), true),
            (Some("  https://example.com  "), true),
        ] {
            match value {
                Some(v) => std::env::set_var("APP_BASE_URL", v),
                None => std::env::remove_var("APP_BASE_URL"),
            }
            assert_eq!(app_base_url_is_set(), expected, "{value:?}");
        }
    }
}
