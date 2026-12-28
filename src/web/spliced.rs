//! 绕过整页 SSR 缓存的动态公开页拼接缓存。
//!
//! 当匿名或登录请求携带查询串（如 `?bench=ssr`、`?utm_source=...`）或 Cookie 绕过
//! `ssr_cache` 整页缓存时，公开页面的正文、元信息与预加载头在同一内容世代内完全不变，
//! 只有 `doc.route`（`<meta property="og:url">` 与 `<div data-vt-route>`）随当前请求变化。
//!
//! 本模块按 `(canonical_path, share.base_url)` 缓存预编译的 [`SplicedTemplate`]（随
//! `ssr_cache` 世代号失效），每次动态请求只需对 `doc.route` 做 HTML 转义并执行微秒级
//! RFC 7932 Brotli 元块拼接，免除重复查询、模板渲染与动态压缩开销。

use std::borrow::Cow;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use moka::sync::Cache;

use crate::compression::splice::SplicedTemplate;
use crate::compression::{self, Encoding};
use crate::models::share::ShareContext;
use crate::ssr_cache::{self, SsrBypassed};

use super::stylesheet_preload_header;

/// 拼接缓存总上限（16 MiB），按实际内存字节计重，随内容世代即时失效并以 5 分钟 TTL 兜底。
const MAX_SPLICED_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const SPLICED_TTL: Duration = Duration::from_secs(300);
const ROUTE_SLOT_TOKEN: &str = "__ygg_route_slot_7f9a3e2c__";

struct SplicedEntry {
    generation: u64,
    share: ShareContext,
    link: Option<HeaderValue>,
    template: SplicedTemplate,
}

static SPLICED_CACHE: LazyLock<Cache<(String, String), Arc<SplicedEntry>>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(MAX_SPLICED_CACHE_BYTES)
        .time_to_live(SPLICED_TTL)
        .weigher(
            |(path, base): &(String, String), entry: &Arc<SplicedEntry>| {
                let bytes = path.len() + base.len() + entry.template.memory_bytes();
                u32::try_from(bytes).unwrap_or(u32::MAX)
            },
        )
        .build()
});

/// 全量失效已编译的拼接模板（与 `ssr_cache::invalidate_ssr_all_public` 同步调用）。
pub(crate) fn invalidate_all() {
    SPLICED_CACHE.invalidate_all();
}

/// 仅失效首页拼接模板（与 `ssr_cache::invalidate_home` 同步调用）。
///
/// 首页仅按 `share.base_url` 区分键，数量极少；在 `ssr_cache::invalidate_home` 推进
/// `home_generation` 后，旧条目会立即被世代比对拒绝，此处无需遍历全表。
pub(crate) fn invalidate_home() {
    // 首页世代号已在 ssr_cache 递增，try_serve 命中旧世代条目时会自动回源重建并覆盖。
}

/// 若路由不含 HTML 特殊字符则零分配借用；否则按 Askama `Html` 规则转义为数字实体，
/// 保证与 Askama 模板直接渲染输出逐字节一致。
fn escape_route(route: &str) -> Cow<'_, str> {
    if !route
        .as_bytes()
        .iter()
        .any(|&b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return Cow::Borrowed(route);
    }
    let mut out = String::with_capacity(route.len() + 16);
    for ch in route.chars() {
        match ch {
            '&' => out.push_str("&#38;"),
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

fn build_response(entry: &SplicedEntry, route: &str, negotiated: Encoding) -> Response {
    let escaped = escape_route(route);
    let (body, content_encoding) = match negotiated {
        Encoding::Brotli => match entry.template.splice(Encoding::Brotli, escaped.as_bytes()) {
            Some(bytes) => (bytes, Some(Encoding::Brotli)),
            None => (
                entry
                    .template
                    .splice(Encoding::Identity, escaped.as_bytes())
                    .expect("Identity 拼接始终可用"),
                None,
            ),
        },
        // Gzip / Deflate / Zstd / Identity 均返回未压缩拼接正文，由外层 compression 中间件按需压缩。
        _ => (
            entry
                .template
                .splice(Encoding::Identity, escaped.as_bytes())
                .expect("Identity 拼接始终可用"),
            None,
        ),
    };

    let mut response = Response::new(Body::from(body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if let Some(link) = &entry.link {
        headers.insert(header::LINK, link.clone());
    }
    if let Some(enc) = content_encoding {
        headers.insert(header::CONTENT_ENCODING, enc.header_value());
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
    response
}

/// 尝试直接从拼接模板缓存服务绕过整页缓存的动态公开页请求。
///
/// 仅在 `ssr_cache` 已启用且本次请求走了 BYPASS 路径、且客户端接受至少一种编码时生效。
pub(super) fn try_serve(
    canonical_path: &str,
    route: &str,
    share: &ShareContext,
    bypass: Option<SsrBypassed>,
) -> Option<Response> {
    let SsrBypassed(Some(negotiated)) = bypass? else {
        return None;
    };
    if !ssr_cache::is_enabled() {
        return None;
    }
    let generation = ssr_cache::current_generation(canonical_path);
    let key = (canonical_path.to_owned(), share.base_url.clone());
    let entry = SPLICED_CACHE.get(&key)?;
    if entry.generation != generation || entry.share != *share {
        return None;
    }
    Some(build_response(&entry, route, negotiated))
}

/// 渲染页面并在合适条件下同步编译、缓存并拼接返回。
///
/// - 对将进入 `ssr_cache` 的普通可缓存请求（`bypass.is_none()`），保持返回未压缩 HTML，
///   不干扰 `ssr_cache` 捕获与高档预压缩；
/// - 对绕过 `ssr_cache` 的 GET 请求，以哨兵路由渲染一次模板、编译 RFC 7932 Brotli 拼接模板，
///   在世代未变时写入缓存，并立即用真实 `route` 拼接返回。
pub(super) fn render_and_store(
    canonical_path: &str,
    route: &str,
    share: ShareContext,
    generation: u64,
    bypass: Option<SsrBypassed>,
    render_with_route: impl FnOnce(&str) -> Result<String, askama::Error>,
) -> Response {
    let Some(SsrBypassed(Some(negotiated))) = bypass.filter(|_| ssr_cache::is_enabled()) else {
        return match render_with_route(route) {
            Ok(html) => finish_plain_html(html),
            Err(error) => {
                tracing::error!("页面模板渲染失败：{error}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        };
    };

    // 哨兵保留 canonical_path 作为路径前缀，确保 PublicShell::new 的导航高亮与容器宽度
    // 推导与真实请求完全一致，且不含 HTML 转义字符。
    let sentinel = format!("{canonical_path}?{ROUTE_SLOT_TOKEN}");
    let html = match render_with_route(&sentinel) {
        Ok(html) => html,
        Err(error) => {
            tracing::error!("页面模板渲染失败：{error}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let max_bytes = crate::config::ssr_cache().max_page_bytes as usize;
    let parts: Vec<&[u8]> = html.split(&sentinel).map(str::as_bytes).collect();
    if (parts.len() == 2 || parts.len() == 3) && html.len() <= max_bytes {
        let link = stylesheet_preload_header(&html);
        let enable_br = compression::algorithms().is_some_and(|a| a.brotli);
        let entry = Arc::new(SplicedEntry {
            generation,
            share: share.clone(),
            link,
            template: SplicedTemplate::compile(&parts, enable_br),
        });
        if ssr_cache::current_generation(canonical_path) == generation {
            SPLICED_CACHE.insert(
                (canonical_path.to_owned(), share.base_url),
                Arc::clone(&entry),
            );
        }
        return build_response(&entry, route, negotiated);
    }

    // 极端兜底（页面正文碰巧含哨兵或超出单页上限）：原样替换回真实路由走未压缩输出。
    let escaped = escape_route(route);
    finish_plain_html(html.replace(&sentinel, &escaped))
}

fn finish_plain_html(html: String) -> Response {
    let link = stylesheet_preload_header(&html);
    let mut response = Html(html).into_response();
    if let Some(link) = link {
        response.headers_mut().insert(header::LINK, link);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use askama::Template;

    #[derive(Template)]
    #[template(path = "pages/article/article_failed.html")]
    struct SamplePublicDoc<'a> {
        doc: super::super::Document<'a>,
        shell: super::super::public::PublicShell,
    }

    #[test]
    fn spliced_brotli_decodes_byte_identical_to_askama_for_arbitrary_routes() {
        let share = ShareContext {
            base_url: "https://example.invalid".into(),
            description: "测试简介".into(),
            site_image: "/og/site.png?v=1".into(),
        };
        let render_doc = |route: &str| {
            let doc = super::super::Document::new("测试标题", route);
            let shell = super::super::public::PublicShell::new(
                &doc,
                share.clone(),
                "https://github.com/example".into(),
            );
            SamplePublicDoc { doc, shell }.render().unwrap()
        };

        let canonical = "/post/demo";
        let sentinel = format!("{canonical}?{ROUTE_SLOT_TOKEN}");
        let base_html = render_doc(&sentinel);
        let parts: Vec<&[u8]> = base_html.split(&sentinel).map(str::as_bytes).collect();
        assert_eq!(
            parts.len(),
            3,
            "公开壳应含 og:url 与 data-vt-route 两处槽位"
        );
        let tpl = SplicedTemplate::compile(&parts, true);

        for route in [
            "/post/demo?bench=ssr",
            "/post/demo?a=1&b=2&c=\"quote\"&d='sq'&e=<tag>",
            "/post/demo?from=首页&k=中文",
            "/post/demo",
        ] {
            let expected = render_doc(route);
            let escaped = escape_route(route);
            let br = tpl.splice(Encoding::Brotli, escaped.as_bytes()).unwrap();
            let decoded = crate::compression::decode(Encoding::Brotli, &br);
            assert_eq!(
                String::from_utf8(decoded).unwrap(),
                expected,
                "route={route}"
            );
        }
    }
}
