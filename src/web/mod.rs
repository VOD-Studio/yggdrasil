//! Axum 页面渲染。

mod about;
mod admin;
mod archives;
mod article;
mod article_comments;
mod auth;
mod changelog;
mod friends;
mod home;
pub(crate) mod not_found;
mod note_reader;
mod notebook;
mod notes_stream;
mod public;
mod search;
pub(crate) mod showcase;
mod writing_guide;

use askama::Template;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Router;

use crate::static_assets;

pub(crate) const DOCUMENT_TRANSITION_STYLE: &str =
    "@media (prefers-reduced-motion:no-preference){@view-transition{navigation:auto}}";

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    use axum::routing::get;

    auth::routes()
        .merge(admin::routes())
        .route("/about", get(about::page))
        .route("/about/components", get(showcase::gallery))
        .route("/about/components/{slug}", get(showcase::detail))
        .route("/about/writing", get(writing_guide::page))
        .route("/changelog", get(changelog::page))
        .merge(archives::routes())
        .merge(friends::routes())
        .merge(home::routes())
        .merge(article::routes())
        .merge(note_reader::routes())
        .merge(notebook::routes())
        .merge(notes_stream::routes())
        .merge(search::routes())
}

struct Document<'a> {
    title: &'a str,
    route: &'a str,
    css: String,
    theme_script: &'static str,
    navigation_script: &'static str,
    transition_style: &'static str,
}

impl<'a> Document<'a> {
    fn new(title: &'a str, route: &'a str) -> Self {
        Self {
            title,
            route,
            css: static_assets::url(static_assets::STYLE_CSS),
            theme_script: crate::theme::THEME_PRELOAD_SCRIPT,
            navigation_script: include_str!(concat!(env!("OUT_DIR"), "/early-navigation.min.js")),
            transition_style: DOCUMENT_TRANSITION_STYLE,
        }
    }
}

fn render(template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => {
            let link = stylesheet_preload_header(&html);
            let mut response = Html(html).into_response();
            if let Some(link) = link {
                response.headers_mut().insert(header::LINK, link);
            }
            response
        }
        Err(error) => {
            tracing::error!("页面模板渲染失败：{error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// 渲染页面模板；若本次请求因数据库/依赖故障进入降级展示，显式附加
/// `Cache-Control: no-store`，避免 SSR 与边缘缓存把故障降级页长期固化。
fn render_with_degraded(template: &impl Template, degraded: bool) -> Response {
    let mut response = render(template);
    if degraded {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// 从完整 HTML 文档的 `<head>` 提取阻塞渲染的同源样式表，拼出 `Link` 预加载响应头。
///
/// 局部 HTML 片段不以 `<!doctype html>` 开头，直接跳过；带 `media="print"` 的非阻塞样式
/// 与 `<noscript>` 中的兜底样式不预加载。
fn stylesheet_preload_header(html: &str) -> Option<HeaderValue> {
    let trimmed = html.trim_start();
    if !trimmed
        .as_bytes()
        .get(..15)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"<!doctype html>"))
    {
        return None;
    }
    let head_end = trimmed.find("</head>")?;
    let head = &trimmed[..head_end];
    let mut links = Vec::new();
    let mut rest = head;
    while let Some(pos) = rest.find("<link") {
        if let Some(ns_pos) = rest[..pos].find("<noscript") {
            let after_ns = &rest[ns_pos + 9..];
            let Some(ns_end) = after_ns.find("</noscript>") else {
                break;
            };
            rest = &after_ns[ns_end + 11..];
            continue;
        }
        rest = &rest[pos + 5..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let attrs = &rest[..end];
        rest = &rest[end + 1..];
        if !attrs.contains(r#"rel="stylesheet""#) || attrs.contains(r#"media="print""#) {
            continue;
        }
        let Some(href_start) = attrs.find(r#"href=""#) else {
            continue;
        };
        let after = &attrs[href_start + 6..];
        let Some(href_end) = after.find('"') else {
            continue;
        };
        let href = &after[..href_end];
        if href.starts_with('/') && !href.starts_with("//") && !links.contains(&href) {
            links.push(href);
        }
    }
    if links.is_empty() {
        return None;
    }
    let total_len: usize = links
        .iter()
        .map(|href| href.len() + "; rel=preload; as=style, ".len() + 2)
        .sum();
    let mut header_value = String::with_capacity(total_len);
    for (idx, href) in links.into_iter().enumerate() {
        if idx > 0 {
            header_value.push_str(", ");
        }
        header_value.push('<');
        header_value.push_str(href);
        header_value.push_str(">; rel=preload; as=style");
    }
    HeaderValue::from_str(&header_value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_preload_extracts_blocking_styles_from_full_documents_only() {
        assert_eq!(
            stylesheet_preload_header(r#"<div><link rel="stylesheet" href="/a.css"></div>"#),
            None
        );
        // 多字节 UTF-8 前缀不得在字节下标 15 处切片 panic。
        assert_eq!(
            stylesheet_preload_header("中文内容超过十五个字节的纯文本片段"),
            None
        );
        let doc = concat!(
            "<!doctype html><html><head>",
            r#"<link rel="icon" href="/favicon.svg">"#,
            r#"<link rel="stylesheet" href="/style.css?v=1234">"#,
            r#"<link id="ygg-admin-css" rel="stylesheet" href="/admin.css?v=5678">"#,
            r#"<link rel="stylesheet" href="/style.css?v=1234">"#,
            r#"<link rel="stylesheet" href="/lightbox/lightbox.css?v=9" media="print" onload="this.media='all'">"#,
            r#"<noscript><link rel="stylesheet" href="/lightbox/lightbox.css?v=9"></noscript>"#,
            r#"<link rel="stylesheet" href="/highlight.css?v=abcd">"#,
            r#"<link rel="stylesheet" href="https://example.invalid/x.css">"#,
            "</head><body>",
            r#"<link rel="stylesheet" href="/ignored-body.css">"#,
            "</body></html>"
        );
        assert_eq!(
            stylesheet_preload_header(doc).unwrap(),
            "</style.css?v=1234>; rel=preload; as=style, </admin.css?v=5678>; rel=preload; as=style, </highlight.css?v=abcd>; rel=preload; as=style"
        );
    }
}
