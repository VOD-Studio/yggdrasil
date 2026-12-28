//! 文章阅读文档。模板直接借用已渲染正文、目录和其它缓存字段。

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};

use crate::api::{comments, posts, settings};
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::post::{
    post_content::{split_content_fragments_cached, ContentFragment},
    post_cover::CoverImage,
    post_meta::group_digits,
};
use crate::models::public_post::PublicPost;
use crate::models::share::{PostShareCard, ShareContext};
use crate::routes::{match_route, Route, RouteTarget};
use crate::ssr_cache::SsrBypassed;
use crate::{static_assets, utils::time};

use super::{
    article_comments::CommentRows, not_found, public::PublicShell, render, spliced, Document,
};

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/post/{slug}", get(page))
        .route("/api/article/comments/{id}", get(comment_rows))
}

async fn page(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    let path = uri.path();
    let Some(RouteTarget::Post { slug }) = match_route(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let route = uri.path_and_query().map_or(path, |value| value.as_str());
    let share = share.map(|Extension(share)| share).unwrap_or_default();
    let bypass = bypass.map(|Extension(value)| value);
    if let Some(response) = spliced::try_serve(path, route, &share, bypass) {
        return response;
    }
    let generation = crate::ssr_cache::current_generation(path);
    let (post, settings) = tokio::join!(
        posts::load_public_post(&slug),
        settings::get_site_settings()
    );
    let github = settings.unwrap_or_default().github_url;
    match post {
        Ok(Some(post)) => {
            let title = format!("{} · Yggdrasil", post.title);
            let fragments = post
                .content_html
                .as_deref()
                .filter(|body| body.contains(r#"<pre data-runnable="true""#))
                .map(split_content_fragments_cached);
            spliced::render_and_store(
                path,
                route,
                share.clone(),
                generation,
                bypass,
                |render_route| {
                    let doc = Document::new(&title, render_route);
                    ArticlePage::new(
                        doc,
                        &post,
                        share.clone(),
                        github.clone(),
                        fragments.as_ref().map(|fragments| fragments.as_slice()),
                    )
                    .render()
                },
            )
        }
        Ok(None) => not_found::page(route, Some(share)).await,
        Err(err) if crate::utils::error::is_not_found(&err) => {
            not_found::page(route, Some(share)).await
        }
        Err(_) => super::public::load_failed(route, share, github),
    }
}

async fn comment_rows(Path(id): Path<i32>) -> Response {
    let response = match comments::get_comments(id).await {
        Ok(comments) => render(&CommentRows::new(comments)),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Template)]
#[template(path = "pages/article/article.html")]
struct ArticlePage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    article: Article<'a>,
    meta: ArticleMeta,
    assets: ReadingAssets,
    body: &'a str,
    sections: Option<Vec<BodySection<'a>>>,
}

impl<'a> ArticlePage<'a> {
    fn new(
        doc: Document<'a>,
        post: &'a PublicPost,
        share: ShareContext,
        github: String,
        fragments: Option<&'a [ContentFragment]>,
    ) -> Self {
        let body = post.content_html.as_deref().unwrap_or_default();
        let meta = ArticleMeta::new(post, &share);
        let shell = PublicShell::new(&doc, share, github);
        Self {
            doc,
            shell,
            article: Article::new(post, true),
            meta,
            assets: ReadingAssets::new(body, fragments.is_some(), post.cover_image.is_some()),
            body,
            sections: fragments.map(body_sections),
        }
    }
}

pub(super) struct Link<'a> {
    pub(super) href: String,
    pub(super) title: &'a str,
}

pub(super) struct Article<'a> {
    pub(super) id: i32,
    pub(super) title: &'a str,
    pub(super) summary: Option<&'a str>,
    pub(super) date: String,
    pub(super) datetime: String,
    pub(super) reading_time: u32,
    pub(super) word_count: String,
    pub(super) tags: Vec<Link<'a>>,
    pub(super) cover: Option<CoverImage>,
    pub(super) toc: Option<&'a str>,
    pub(super) previous: Option<Link<'a>>,
    pub(super) next: Option<Link<'a>>,
}

impl<'a> Article<'a> {
    pub(super) fn new(post: &'a PublicPost, responsive_cover: bool) -> Self {
        let date = post.published_at.unwrap_or(post.created_at);
        let neighbor = |post: &'a crate::models::post::PostNav| Link {
            href: Route::PostDetail {
                slug: post.slug.clone(),
            }
            .to_string(),
            title: &post.title,
        };
        Self {
            id: post.id,
            title: &post.title,
            summary: post
                .summary
                .as_deref()
                .filter(|text| !text.trim().is_empty()),
            date: time::ymd(&date, '.'),
            datetime: time::ymd(&date, '-'),
            reading_time: post.reading_time,
            word_count: group_digits(post.word_count),
            tags: post
                .tags
                .iter()
                .map(|tag| Link {
                    href: Route::TagDetail { tag: tag.clone() }.to_string(),
                    title: tag,
                })
                .collect(),
            cover: post
                .cover_image
                .clone()
                .map(|source| CoverImage::new(source, responsive_cover)),
            toc: post.toc_html.as_deref().filter(|text| !text.is_empty()),
            previous: post.prev_post.as_ref().map(neighbor),
            next: post.next_post.as_ref().map(neighbor),
        }
    }
}

struct ArticleMeta {
    description: String,
    title: String,
    url: String,
    image: String,
    published: String,
}

impl ArticleMeta {
    fn new(post: &PublicPost, share: &ShareContext) -> Self {
        let published = post.published_at.unwrap_or(post.created_at);
        let card = PostShareCard::from_public_post(post);
        Self {
            url: format!("{}/post/{}", share.base_url, post.slug),
            image: format!("{}{}", share.base_url, card.image_path(&post.slug)),
            title: card.title,
            description: if card.summary.is_empty() {
                share.description.clone()
            } else {
                card.summary
            },
            published: published.to_rfc3339(),
        }
    }
}

struct ReadingAssets {
    enhance: String,
    lightbox_js: String,
    lightbox_css: String,
    has_media: bool,
    highlight: Option<String>,
    katex: Option<String>,
    article: String,
    runner: Option<String>,
    runner_css: Option<String>,
    versions: String,
}

impl ReadingAssets {
    fn new(body: &str, runner: bool, has_cover: bool) -> Self {
        let styles = MarkdownStyles::for_html(body);
        Self {
            enhance: static_assets::url(static_assets::ENHANCE_JS),
            lightbox_js: static_assets::url(static_assets::LIGHTBOX_JS),
            lightbox_css: static_assets::url(static_assets::LIGHTBOX_CSS),
            has_media: has_cover || body.contains("<img") || body.contains("mermaid-diagram"),
            article: static_assets::url(static_assets::ARTICLE_JS),
            runner: runner.then(|| static_assets::url(static_assets::ARTICLE_RUNNER_JS)),
            runner_css: runner.then(|| static_assets::url(static_assets::RUNNER_CSS)),
            versions: static_assets::versions_json(),
            highlight: styles
                .highlight
                .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
            katex: styles
                .katex
                .then(|| static_assets::url(static_assets::KATEX_CSS)),
        }
    }
}

pub(super) enum BodySection<'a> {
    Html(&'a str),
    Runnable(Runnable<'a>),
}

#[derive(Template)]
#[template(path = "components/reading/runner_block.html")]
pub(super) struct Runnable<'a> {
    index: usize,
    language: &'a str,
    source_json: String,
    overrides_json: String,
    highlighted: std::borrow::Cow<'a, str>,
    lines: usize,
    digits: usize,
    gutter: String,
}

impl<'a> Runnable<'a> {
    pub(super) fn new(
        index: usize,
        language: &'a str,
        source: &str,
        overrides: Option<&crate::infra::runner_config::ResourceLimits>,
        highlighted: &'a str,
    ) -> Self {
        let lines = source.split('\n').count();
        Self {
            index,
            language,
            source_json: serde_json::to_string(source).expect("字符串可以序列化"),
            overrides_json: serde_json::to_string(&overrides).unwrap_or_else(|_| "null".into()),
            highlighted: if highlighted.is_empty() {
                crate::utils::html::escape_html(source).into()
            } else {
                highlighted.into()
            },
            lines,
            digits: lines.to_string().len(),
            gutter: (1..=lines).map(|line| format!("{line}\n")).collect(),
        }
    }
}

pub(super) fn body_sections(fragments: &[ContentFragment]) -> Vec<BodySection<'_>> {
    fragments
        .iter()
        .enumerate()
        .map(|(index, fragment)| match fragment {
            ContentFragment::Html(html) => BodySection::Html(html),
            ContentFragment::Runnable {
                lang,
                source,
                overrides,
                highlighted,
            } => BodySection::Runnable(Runnable::new(
                index,
                lang,
                source,
                overrides.as_ref(),
                highlighted,
            )),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_document_keeps_body_assets_metadata_and_links() {
        let now = chrono::Utc::now();
        let post = PublicPost {
            id: 7,
            author_id: 1,
            title: "标题与 <符号>".into(),
            slug: "article".into(),
            summary: Some("   这里是摘要   ".into()),
            content_html: Some(r#"<pre><code>正文</code></pre><p class="katex">公式</p>"#.into()),
            published_at: Some(now),
            created_at: now,
            updated_at: now,
            tags: vec!["Rust 编程".into()],
            cover_image: Some("/images/samples/clay-circle.webp".into()),
            reading_time: 7,
            word_count: 1234,
            toc_html: Some(r##"<ul><li><a href="#chapter">目录</a></li></ul>"##.into()),
            prev_post: None,
            next_post: Some(crate::models::post::PostNav {
                slug: "next".into(),
                title: "下一篇标题".into(),
            }),
        };
        let page = ArticlePage::new(
            Document::new("标题与 <符号> · Yggdrasil", "/post/article"),
            &post,
            ShareContext {
                base_url: "https://example.invalid".into(),
                ..Default::default()
            },
            String::new(),
            None,
        );
        let html = page.render().unwrap();
        assert_eq!(html.matches("property=\"og:title\"").count(), 1);
        assert!(html.contains(r#"property="og:type" content="article""#));
        assert!(
            html.contains(r#"property="og:url" content="https://example.invalid/post/article""#)
        );
        assert!(html.contains(r#"data-vt-post-id="7" data-vt-role="title""#));
        assert!(html.contains(r#"href="/tags/Rust%20%E7%BC%96%E7%A8%8B""#));
        assert!(html.contains(r#"href="/post/next""#));
        assert!(html.contains("1,234 字"));
        assert!(!html.contains("<符号>"));
        assert!(html.contains(r##"<ul><li><a href="#chapter">目录</a></li></ul>"##));
        assert!(html.contains(r#"<pre><code>正文</code></pre>"#));
        assert!(html.contains("/highlight.css"));
        assert!(html.contains("/katex/katex.min.css"));
    }
}
