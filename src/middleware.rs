//! Axum 中间件（cache-control、admin 守卫、panic 捕获、旧发布资源保留窗口等）。
//! 响应压缩位于 `crate::compression`。整体 server-only。

/// CodeMirror 的 ES 模块分包使用 Rolldown 的 12 位内容哈希。
fn is_hashed_codemirror_file(path: &str) -> bool {
    let Some((name, hash)) = path
        .strip_prefix("/codemirror/chunks/")
        .and_then(|file| file.strip_suffix(".js"))
        .and_then(|file| file.rsplit_once('.'))
    else {
        return false;
    };
    let valid = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    !name.is_empty() && valid(name) && hash.len() == 12 && valid(hash)
}

pub(crate) fn is_legacy_browser_asset(path: &str) -> bool {
    crate::static_assets::LEGACY.contains(&path)
}

/// rustdoc 产物里文件名带内容哈希、内容永不变化的文件：
/// - `/doc/static.files/<名字>-<8 位十六进制>.<扩展名>`（样式、脚本、字体，如
///   `rustdoc-0c87338a.css`、`SourceSerif4-Regular-6b053e98.ttf.woff2`）；
/// - `/doc/search.index/<列>/<十六进制>.js`（搜索索引分片，按内容哈希命名）。
///
/// `/doc/search.index/root.js`、`doc-shell.js`、`theme.css` 等固定文件名不在此列。
fn is_hashed_doc_file(path: &str) -> bool {
    let is_hex = |s: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    if let Some(file) = path.strip_prefix("/doc/static.files/") {
        return !file.contains('/')
            && file
                .split_once('.')
                .and_then(|(stem, _)| stem.rsplit_once('-'))
                .is_some_and(|(name, hash)| !name.is_empty() && is_hex(hash, 8..=8));
    }
    if let Some(rest) = path.strip_prefix("/doc/search.index/") {
        return rest
            .split_once('/')
            .and_then(|(column, file)| Some((column, file.strip_suffix(".js")?)))
            .is_some_and(|(column, hash)| !column.is_empty() && is_hex(hash, 8..=64));
    }
    false
}

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// 其余公开 GET 的默认值：5 分钟新鲜期，过期后 1 小时内可先给旧内容再后台校验。
const PUBLIC_DEFAULT: &str = "public, max-age=300, stale-while-revalidate=3600";

/// 规范化页面路由的单个尾斜杠，供 HTML 缓存白名单与 CDN 精准清理使用。
/// 对 `GET`/`HEAD` 且去掉单个尾斜杠后命中页面路由的地址返回规范路径（保留查询串）。
pub(crate) fn canonical_trailing_slash_redirect(
    method: &axum::http::Method,
    uri: &axum::http::Uri,
) -> Option<String> {
    use axum::http::Method;

    if *method != Method::GET && *method != Method::HEAD {
        return None;
    }
    let path = uri.path();
    let stripped = path.strip_suffix('/')?;
    // 根路径 `/` 去掉后为空；`//...` 为协议相对路径（防开放重定向）；
    // `/archives//` 去掉一个 `/` 仍以 `/` 结尾，交由 404 处理（与路由器一致）。
    if stripped.is_empty() || stripped.starts_with("//") || stripped.ends_with('/') {
        return None;
    }
    crate::routes::match_route(stripped)?;
    Some(match uri.query() {
        Some(query) => format!("{stripped}?{query}"),
        None => stripped.to_owned(),
    })
}

/// 将带单个尾斜杠的已知页面路由以 `308 Permanent Redirect` 规范化到无尾斜杠路径。
pub(crate) async fn strip_trailing_slash(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;

    if let Some(target) = canonical_trailing_slash_redirect(req.method(), req.uri()) {
        return axum::response::Redirect::permanent(&target).into_response();
    }
    next.run(req).await
}

/// 根据请求路径、查询串和方法决定公开页面的 Cache-Control 头。
/// 返回 None 表示不添加缓存头（保留现有行为或避免覆盖）。
pub(crate) fn cache_control_for_path(
    path: &str,
    query: Option<&str>,
    method: &axum::http::Method,
) -> Option<axum::http::HeaderValue> {
    use axum::http::{HeaderValue, Method};

    // 只对 GET/HEAD 请求添加缓存头
    if *method != Method::GET && *method != Method::HEAD {
        return None;
    }

    // 可撤回的笔记与受保护图片不缓存，包含未公开时的 404 响应。
    if path == "/notes" || path.starts_with("/notes/") {
        return Some(HeaderValue::from_static("no-store"));
    }
    if path.starts_with("/admin/notes")
        || path == "/admin/notebooks"
        || path.starts_with("/note-media/")
    {
        return Some(HeaderValue::from_static("private, no-store"));
    }
    if path.starts_with("/api") {
        return None;
    }

    // 管理后台和认证页面：不缓存
    if crate::routes::is_admin_path(path) || path == "/login" || path == "/register" {
        return None;
    }

    // 前一发布的分包由保留窗口服务并自带缓存策略。
    if path.starts_with("/pkg/") {
        return Some(HeaderValue::from_static("public, no-cache"));
    }

    // rustdoc 与 CodeMirror 的哈希命名产物内容永不变化。
    if is_hashed_doc_file(path) || is_hashed_codemirror_file(path) {
        return Some(HeaderValue::from_static(IMMUTABLE));
    }

    // 固定路径的脚本和样式 会随部署变化。`?v=` 等于当前内容版本号的地址
    // （`static_assets::url` 生成）内容不会再变，可长期缓存；其余每次使用前须校验。
    if path.ends_with(".wasm") || path.ends_with(".js") || path.ends_with(".css") {
        return Some(HeaderValue::from_static(
            if crate::static_assets::is_current(path, query) {
                IMMUTABLE
            } else {
                "public, no-cache"
            },
        ));
    }

    // 其余公开资源：5 分钟新鲜期，过期后 1 小时内可提供过期内容并后台重新验证。
    // 服务端渲染的 HTML 在 `add_cache_control` 里按响应类型另行改成 `no-cache`。
    Some(HeaderValue::from_static(PUBLIC_DEFAULT))
}

/// 服务端渲染的 HTML 只在源站能主动失效时才允许共享缓存：白名单匿名页由
/// `ssr_cache::cache_public_html` 自行设置（边缘缓存 + 写入后清 EdgeOne），其余页面
/// （查询串变体、搜索、404 等）一律 `no-cache`，否则 CDN 会把改过或删掉的内容再给 5 分钟。
/// `/doc/` 下是随发版更新的静态 rustdoc 页面，不在此列。
fn is_dynamic_html(path: &str, response: &axum::response::Response) -> bool {
    !path.starts_with("/doc/")
        && response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/html"))
}

/// Axum 中间件：为公开页面和静态资源附加 Cache-Control 头。
pub(crate) async fn add_cache_control(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::header;

    let path = req.uri().path().to_string();
    let cache_value = cache_control_for_path(&path, req.uri().query(), req.method());

    let mut response = next.run(req).await;

    // 长期缓存只给成功响应：哈希文件名的 404（旧页面请求已下线的分包、新页面先于文件到达）
    // 若带 immutable，浏览器与 CDN 会把「不存在」记一年。
    let cacheable_status =
        response.status().is_success() || response.status() == axum::http::StatusCode::NOT_MODIFIED;
    let cache_value = cache_value.map(|value| {
        if (!cacheable_status && value == IMMUTABLE)
            || (value == PUBLIC_DEFAULT && is_dynamic_html(&path, &response))
        {
            axum::http::HeaderValue::from_static("public, no-cache")
        } else {
            value
        }
    });

    if let Some(value) = cache_value {
        // 仅当响应尚未设置 Cache-Control 时才添加，避免覆盖已有策略
        response
            .headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert(value);
    }

    response
}

/// 请求处理 panic 时返回给客户端的固定文案；panic 内容只写日志。
const PANIC_RESPONSE_BODY: &str = "服务器内部错误";

/// 把 handler 及其内层中间件在响应头发出前的 panic 转成 500。
pub(crate) fn catch_panic_layer() -> tower_http::catch_panic::CatchPanicLayer<
    fn(Box<dyn std::any::Any + Send + 'static>) -> axum::response::Response,
> {
    tower_http::catch_panic::CatchPanicLayer::custom(panic_response)
}

fn panic_response(err: Box<dyn std::any::Any + Send + 'static>) -> axum::response::Response {
    use axum::response::IntoResponse;

    let message = err
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| err.downcast_ref::<&str>().copied())
        .unwrap_or("未知 panic 负载");
    tracing::error!(panic = message, "请求处理 panic，返回 500");
    // 显式 no-store：panic 越过 add_cache_control 展开，响应不会带任何 Cache-Control，
    // CDN 可能按默认规则缓存这个 500。
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        [
            (axum::http::header::CACHE_CONTROL, "no-store"),
            (
                axum::http::header::CONTENT_TYPE,
                "text/plain; charset=utf-8",
            ),
        ],
        PANIC_RESPONSE_BODY,
    )
        .into_response()
}

/// Axum 中间件：`/admin*` 的 SSR 层认证守卫。
///
/// - 只拦截 `/admin*`；复用 `get_user_by_token`（含 `session_generation` 校验）；
/// - 无 token、token 无效/过期或非管理员直接 302 跳转 `/login`；
/// - 仅 DB 错误时 **fail-open** 放行，由客户端 `AdminLayout` 兜底，避免 DB 抖动误踢已登录管理员。
pub(crate) async fn admin_guard(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::body::Body;
    use axum::http::{header, StatusCode};
    use axum::response::Response;

    let path = req.uri().path().to_string();
    if !crate::routes::is_admin_path(&path) {
        return next.run(req).await;
    }

    // 从 Cookie 头读 session token（与 export.rs / upload.rs 同款手法）。
    let cookie = req
        .headers()
        .get("cookie")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let token = crate::auth::session::parse_session_token(cookie);

    let session = match token {
        Some(t) => Some(crate::api::auth::get_user_by_token(t).await),
        None => None,
    };

    let role = session.as_ref().map(|result| {
        result
            .as_ref()
            .map(|user| user.as_ref().map(|user| user.role.clone()))
    });
    if admin_guard_allows(role) {
        if let Some(Ok(Some(user))) = session {
            req.extensions_mut().insert(user);
        }
        let mut response = next.run(req).await;
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("private, no-store"),
        );
        response
    } else {
        Response::builder()
            .status(StatusCode::FOUND)
            .header(header::LOCATION, "/login")
            .header(header::CACHE_CONTROL, "private, no-store")
            .body(Body::empty())
            .expect("静态 302 重定向响应（合法 status + 固定 header + 空 body）必然构造成功")
    }
}

/// [`admin_guard`] 的放行判定。
///
/// `session` 为 `None` 表示请求没有 session cookie；`Some(Ok(None))` 表示 token
/// 无效、过期或世代号不匹配。只有查询出错（`Some(Err(_))`）才 fail-open。
fn admin_guard_allows<E>(
    session: Option<Result<Option<crate::models::user::UserRole>, E>>,
) -> bool {
    use crate::models::user::UserRole;
    match session {
        Some(Ok(Some(role))) => role == UserRole::Admin,
        // DB 抖动：fail-open，交给客户端兜底。
        Some(Err(_)) => true,
        // 无 token / token 无效：明确未登录，拦截。
        None | Some(Ok(None)) => false,
    }
}

/// 给 GET 响应附加请求开始时的 SSR 世代号，便于观察各页面的缓存失效。
pub(crate) async fn ssr_generation_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if req.method() != axum::http::Method::GET {
        return next.run(req).await;
    }
    let generation = crate::ssr_cache::current_generation(req.uri().path());
    let mut response = next.run(req).await;
    response.headers_mut().insert(
        "x-ssr-generation",
        axum::http::HeaderValue::from(generation),
    );
    response
}

/// Axum 中间件：把分享元信息所需的站点信息（地址、简介、站点图地址）放进 GET 请求
/// 扩展，页面处理函数通过 Axum Extension 读取（类型见 [`crate::models::share::ShareContext`]）。位于 HTML 缓存内层，
/// 缓存命中时不执行。
pub(crate) async fn share_context_middleware(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if req.method() == axum::http::Method::GET {
        let ctx = crate::api::og::share_context().await;
        req.extensions_mut().insert(ctx);
    }
    next.run(req).await
}

/// Axum 中间件：为所有响应附加 Server / X-Yggdrasil-Version / X-Yggdrasil-Git / X-Yggdrasil-Hash 头。
/// 数据源与启动日志 `log_build_info()` 同源（`crate::build_info::BUILD_INFO`）。
/// 受 `EXPOSE_VERSION_HEADERS` 控制——该开关在 `startup.rs` 决定是否挂载本层。
///
/// 暴露 hash 头的原因：tag 精确 checkout 时 `git describe` 只返回纯 tag 名（如 `v0.10.1`），
/// 不含 commit hash；单独暴露 `git_hash`（完整 40 位）以精确定位线上二进制对应的提交。
pub(crate) async fn version_headers_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(
        axum::http::header::SERVER,
        axum::http::HeaderValue::from_str(&format!(
            "yggdrasil/{}",
            crate::build_info::BUILD_INFO.version
        ))
        .unwrap_or_else(|_| axum::http::HeaderValue::from_static("yggdrasil")),
    );
    h.insert(
        axum::http::header::HeaderName::from_static("x-yggdrasil-version"),
        axum::http::HeaderValue::from_static(crate::build_info::BUILD_INFO.version),
    );
    h.insert(
        axum::http::header::HeaderName::from_static("x-yggdrasil-git"),
        axum::http::HeaderValue::from_str(crate::build_info::BUILD_INFO.git_describe)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("unknown")),
    );
    h.insert(
        axum::http::header::HeaderName::from_static("x-yggdrasil-hash"),
        axum::http::HeaderValue::from_str(crate::build_info::BUILD_INFO.git_hash)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("unknown")),
    );
    response
}

/// 解析旧发布目录中可能命中的分包和已移除的固定路径资源。URI path 保持百分号编码原样映射，
/// 任何非常规组件（`..`、
/// 根/父目录引用）都不是 Normal 分量，直接拒绝；文件不存在返回 None。
fn previous_asset_file(previous_root: &std::path::Path, path: &str) -> Option<std::path::PathBuf> {
    use std::path::Component;
    use std::path::Path;

    let rel = path.strip_prefix('/')?;
    let top = rel.split('/').next()?;
    if top != "pkg" && !is_legacy_browser_asset(path) && !is_hashed_codemirror_file(path) {
        return None;
    }
    let rel_path = Path::new(rel);
    if rel_path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    let file = previous_root.join(rel_path);
    file.is_file().then_some(file)
}

/// 上一发布资源保留窗口。版本参数匹配时取旧文件，已下线的分包则在当前站点
/// 返回 404 后回退。两种情况都支持静态 Brotli 协商。
pub(crate) struct PreviousAssets {
    root: std::path::PathBuf,
    versions: std::collections::HashMap<&'static str, String>,
}

impl PreviousAssets {
    pub(crate) fn new(root: std::path::PathBuf) -> Self {
        let versions =
            crate::static_assets::read_previous_versions(&root).unwrap_or_else(|error| {
                tracing::warn!(dir = %root.display(), %error, "无法读取上一发布的版本表");
                Default::default()
            });
        Self { root, versions }
    }

    pub(crate) async fn serve(
        &self,
        req: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        use axum::http::{Method, StatusCode};

        if !matches!(*req.method(), Method::GET | Method::HEAD) {
            return next.run(req).await;
        }
        let uri = req.uri();
        let path = uri.path();
        let requested = crate::static_assets::requested_version(uri.query());
        if let Some(version) = requested {
            if self
                .versions
                .get(path)
                .is_some_and(|previous| previous == version)
                && !crate::static_assets::is_current(path, uri.query())
            {
                let file = self.root.join(path.trim_start_matches('/'));
                if let Some(response) =
                    serve_previous(&file, req.method().clone(), req.headers().clone(), true).await
                {
                    return response;
                }
            }
        }
        if !(path.starts_with("/pkg/")
            || is_legacy_browser_asset(path)
            || is_hashed_codemirror_file(path))
        {
            return next.run(req).await;
        }
        let path = path.to_owned();
        let method = req.method().clone();
        let headers = req.headers().clone();
        let response = next.run(req).await;
        if response.status() == StatusCode::NOT_FOUND {
            if let Some(file) = previous_asset_file(&self.root, &path) {
                if let Some(asset) =
                    serve_previous(&file, method, headers, !is_legacy_browser_asset(&path)).await
                {
                    return asset;
                }
            }
        }
        response
    }
}

async fn serve_previous(
    file: &std::path::Path,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    immutable: bool,
) -> Option<axum::response::Response> {
    use axum::body::Body;
    use axum::http::{header, HeaderValue, Request, StatusCode};
    use tower::ServiceExt;

    let mut request = Request::new(Body::empty());
    *request.method_mut() = method;
    *request.headers_mut() = headers;
    let mut response = tower_http::services::ServeFile::new(file)
        .precompressed_br()
        .oneshot(request)
        .await
        .ok()?
        .map(Body::new);
    if !response.status().is_success() && response.status() != StatusCode::NOT_MODIFIED {
        return None;
    }
    let headers = response.headers_mut();
    let cache = if immutable {
        IMMUTABLE
    } else {
        "public, no-cache"
    };
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert("x-previous-release", HeaderValue::from_static("1"));
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::{cache_control_for_path, previous_asset_file};
    use axum::http::{header, Method, Request, StatusCode};
    use tower::ServiceExt;

    const NO_CACHE: &str = "public, no-cache";
    const NO_STORE: &str = "no-store";
    const PRIVATE_NO_STORE: &str = "private, no-store";
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";
    const PUBLIC_DEFAULT: &str = "public, max-age=300, stale-while-revalidate=3600";

    fn req_get(uri: &str) -> Request<axum::body::Body> {
        Request::get(uri).body(axum::body::Body::empty()).unwrap()
    }

    fn cache_val(path: &str, method: &Method) -> Option<String> {
        cache_control_for_path(path, None, method).map(|v| v.to_str().unwrap().to_owned())
    }

    #[test]
    fn admin_guard_redirects_invalid_session_and_fails_open_only_on_db_error() {
        use super::admin_guard_allows;
        use crate::models::user::UserRole;

        assert!(!admin_guard_allows::<()>(None));
        assert!(!admin_guard_allows::<()>(Some(Ok(None))));
        assert!(!admin_guard_allows::<()>(Some(Ok(Some(UserRole::Blocked)))));
        assert!(admin_guard_allows::<()>(Some(Ok(Some(UserRole::Admin)))));
        let db_error: Result<Option<UserRole>, &str> = Err("db down");
        assert!(admin_guard_allows(Some(db_error)));
    }

    #[test]
    fn previous_asset_window_only_serves_hashed_dirs_inside_root() {
        let root = std::env::temp_dir().join("ygg-prev-asset-test");
        let pkg = root.join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm"),
            b"wasm",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("uploads")).unwrap();
        std::fs::write(root.join("uploads").join("secret.txt"), b"secret").unwrap();

        assert_eq!(
            previous_asset_file(&root, "/pkg/legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm"),
            Some(pkg.join("legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm"))
        );
        for blocked in [
            "/pkg/missing.js",
            "/pkg/",
            "/assets/legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm",
            "/uploads/secret.txt",
            "/api/posts",
            "/pkg/../uploads/secret.txt",
            "/pkg/%2e%2e/uploads/secret.txt",
        ] {
            assert_eq!(previous_asset_file(&root, blocked), None, "path: {blocked}");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cache_control_for_path_cases() {
        let get_head: &[Method] = &[Method::GET, Method::HEAD];
        let get_only: &[Method] = &[Method::GET];
        let post_only: &[Method] = &[Method::POST];

        type Cases<'a> = (&'a [&'a str], &'a [Method], Option<&'a str>);
        let groups: &[Cases<'_>] = &[
            (
                &["/", "/post/hello-world", "/tags/rust"],
                get_only,
                Some(PUBLIC_DEFAULT),
            ),
            (&["/"], &[Method::HEAD], Some(PUBLIC_DEFAULT)),
            (
                &["/doc/yggdrasil/index.html"],
                get_only,
                Some(PUBLIC_DEFAULT),
            ),
            (
                &["/notes", "/notes/example", "/notes/book/1"],
                get_head,
                Some(NO_STORE),
            ),
            (
                &["/admin/notes/edit/1", "/note-media/example"],
                get_only,
                Some(PRIVATE_NO_STORE),
            ),
            (
                &[
                    "/style.css",
                    "/admin.css",
                    "/highlight.css",
                    "/tiptap/editor.css",
                    "/tiptap/comment.css",
                    "/xterm/terminal.css",
                    "/tiptap/editor.js",
                    "/tiptap/comment.js",
                    "/codemirror/editor.js",
                    "/codemirror/editor-module.js",
                    "/yggdrasil-core/yggdrasil-public.js",
                    "/yggdrasil-core/yggdrasil-enhance.js",
                    "/pkg/yggdrasil.AbCdEfGhIjKlMnOpQrStUv.js",
                    "/pkg/chunk_12.AbCdEfGhIjKlMnOpQrStUv.wasm",
                    "/pkg/__wasm_split_manifest.json",
                ],
                get_head,
                Some(NO_CACHE),
            ),
            // rustdoc 哈希产物 immutable，固定文件名与不合规范路径仍校验。
            (
                &[
                    "/doc/static.files/rustdoc-0c87338a.css",
                    "/doc/static.files/main-417ebf0a.js",
                    "/doc/static.files/FiraSans-Regular-0fe48ade.woff2",
                    "/doc/static.files/SourceSerif4-Regular-6b053e98.ttf.woff2",
                    "/doc/search.index/type/c76a8883ca.js",
                    "/doc/search.index/crateNames/69ed7a0c47.js",
                ],
                get_only,
                Some(IMMUTABLE),
            ),
            (
                &[
                    "/doc/search.index/root.js",
                    "/doc/doc-shell.js",
                    "/doc/theme.css",
                    "/doc/static.files/rustdoc.css",
                    "/doc/static.files/rustdoc-0C87338A.css",
                    "/doc/static.files/sub/rustdoc-0c87338a.css",
                    "/doc/search.index/type/latest.js",
                ],
                get_only,
                Some(NO_CACHE),
            ),
            // API / 后台 / 认证页与非 GET/HEAD 不附加缓存头。
            (
                &[
                    "/api/posts",
                    "/admin",
                    "/admin/posts",
                    "/login",
                    "/register",
                ],
                get_only,
                None,
            ),
            (&["/", "/post/hello-world", "/style.css"], post_only, None),
        ];

        for &(paths, methods, expected) in groups {
            for path in paths {
                for method in methods {
                    assert_eq!(
                        cache_val(path, method).as_deref(),
                        expected,
                        "{method} {path}"
                    );
                }
            }
        }
    }

    #[test]
    #[serial_test::serial]
    fn only_current_asset_version_is_immutable() {
        let root = std::env::temp_dir().join(format!("ygg-cache-control-{}", std::process::id()));
        let path = crate::static_assets::PUBLIC_JS;
        std::fs::create_dir_all(root.join("yggdrasil-core")).unwrap();
        std::fs::write(root.join(path.trim_start_matches('/')), "1").unwrap();
        let previous = std::env::var_os("LEPTOS_SITE_ROOT");
        std::env::set_var("LEPTOS_SITE_ROOT", &root);

        let url = crate::static_assets::url(path);
        let (_, current) = url.split_once('?').unwrap();
        for (query, expected) in [
            (Some(current), IMMUTABLE),
            // 滚动发布期间旧版本号拿到的是新内容，不得长期缓存。
            (Some("v=0123456789abcdef"), NO_CACHE),
            (None, NO_CACHE),
        ] {
            let val = cache_control_for_path(path, query, &Method::GET)
                .map(|v| v.to_str().unwrap().to_owned());
            assert_eq!(val.as_deref(), Some(expected), "query={query:?}");
        }

        match previous {
            Some(value) => std::env::set_var("LEPTOS_SITE_ROOT", value),
            None => std::env::remove_var("LEPTOS_SITE_ROOT"),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn add_cache_control_handles_missing_hashed_and_dynamic_html() {
        fn html() -> axum::response::Response {
            use axum::response::IntoResponse;
            axum::response::Html("<p>page</p>").into_response()
        }
        let app = axum::Router::new()
            .route(
                "/doc/static.files/rustdoc-0c87338a.css",
                axum::routing::get(|| async { "css" }),
            )
            .route("/", axum::routing::get(|| async { html() }))
            .route("/search", axum::routing::get(|| async { html() }))
            .route(
                "/preset",
                axum::routing::get(|| async {
                    (
                        [(header::CACHE_CONTROL, "public, max-age=0, s-maxage=60")],
                        html(),
                    )
                }),
            )
            .route(
                "/doc/yggdrasil/index.html",
                axum::routing::get(|| async { html() }),
            )
            .route("/favicon.svg", axum::routing::get(|| async { "<svg/>" }))
            .layer(axum::middleware::from_fn(|req, next| {
                super::add_cache_control(req, next)
            }));

        for (uri, status, expected_cc) in [
            (
                "/doc/static.files/rustdoc-0c87338a.css",
                StatusCode::OK,
                IMMUTABLE,
            ),
            (
                "/doc/static.files/rustdoc-deadbeef.css",
                StatusCode::NOT_FOUND,
                NO_CACHE,
            ),
            (
                "/pkg/chunk_1.AbCdEfGhIjKlMnOpQrStUv.wasm",
                StatusCode::NOT_FOUND,
                NO_CACHE,
            ),
            ("/?utm_source=x", StatusCode::OK, NO_CACHE),
            ("/search?q=rust", StatusCode::OK, NO_CACHE),
            ("/preset", StatusCode::OK, "public, max-age=0, s-maxage=60"),
            ("/doc/yggdrasil/index.html", StatusCode::OK, PUBLIC_DEFAULT),
            ("/favicon.svg", StatusCode::OK, PUBLIC_DEFAULT),
        ] {
            let resp = app.clone().oneshot(req_get(uri)).await.unwrap();
            assert_eq!(resp.status(), status, "uri: {uri}");
            assert_eq!(
                resp.headers()[header::CACHE_CONTROL],
                expected_cc,
                "uri: {uri}"
            );
        }
    }

    #[tokio::test]
    async fn panic_in_public_page_returns_uncached_500() {
        async fn boom() -> &'static str {
            panic!("内部细节 secret")
        }

        let app = axum::Router::new()
            .route("/post/x", axum::routing::get(boom))
            .layer(axum::middleware::from_fn(|req, next| {
                super::add_cache_control(req, next)
            }))
            .layer(super::catch_panic_layer());

        let response = app.oneshot(req_get("/post/x")).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.headers()[header::CACHE_CONTROL], NO_STORE);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = std::str::from_utf8(&body).unwrap();
        assert_eq!(body, "服务器内部错误");
        assert!(!body.contains("secret"));
    }

    #[tokio::test]
    async fn strip_trailing_slash_redirects_only_canonical_page_routes() {
        let app = axum::Router::new()
            .fallback(|| async { "ok" })
            .layer(axum::middleware::from_fn(super::strip_trailing_slash));

        for (method, uri, expected_location) in [
            (Method::GET, "/archives/", Some("/archives")),
            (Method::HEAD, "/archives/", Some("/archives")),
            (Method::GET, "/post/hello/?tab=1", Some("/post/hello?tab=1")),
            (Method::GET, "/notes/book/3/", Some("/notes/book/3")),
            (Method::GET, "/admin/", Some("/admin")),
            (Method::GET, "/login/", Some("/login")),
            (Method::GET, "/", None),
            (Method::POST, "/archives/", None),
            (Method::GET, "/archives//", None),
            (Method::GET, "//evil.com/", None),
            (Method::GET, "/post/", None),
            (Method::GET, "/doc/", None),
            (Method::GET, "/api/healthz/", None),
        ] {
            let req = axum::extract::Request::builder()
                .method(method.clone())
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            match expected_location {
                Some(loc) => {
                    assert_eq!(
                        resp.status(),
                        StatusCode::PERMANENT_REDIRECT,
                        "{method} {uri}"
                    );
                    assert_eq!(resp.headers()[header::LOCATION], loc, "{method} {uri}");
                }
                None => {
                    assert_eq!(resp.status(), StatusCode::OK, "{method} {uri}");
                }
            }
        }
    }
}
