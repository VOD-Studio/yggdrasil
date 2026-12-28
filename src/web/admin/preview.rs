//! 管理员文章预览复用读者正文、目录和运行器，不进入公开缓存。

use std::sync::Arc;

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::api::{admin_stats, posts};
use crate::components::admin_layout::AdminPage;
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::post::post_content::{split_content_fragments_cached, ContentFragment};
use crate::db::pool::get_conn;
use crate::models::post::PostStatus;
use crate::models::public_post::PublicPost;
use crate::models::user::SessionUser;
use crate::routes::Route;
use crate::static_assets;
use crate::web::article::{body_sections, Article, BodySection};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(
    uri: OriginalUri,
    Path(slug): Path<String>,
    user: Option<Extension<SessionUser>>,
) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::PostPreview);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (post, counts) = tokio::join!(
        PreviewPost::load(&slug),
        admin_stats::load_admin_nav_counts()
    );
    let content = post.as_ref().map(PreviewPost::view);
    let assets = content.as_ref().map(PreviewAssets::new);
    render(&PreviewDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::PostPreview, Some(&user), counts.ok()),
        body: PreviewBody { content },
        assets,
        script: static_assets::url(static_assets::ADMIN_PREVIEW_JS),
    })
}

pub(super) async fn fragment(
    Path(slug): Path<String>,
    user: Option<Extension<SessionUser>>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let post = PreviewPost::load(&slug).await;
    render(&PreviewBody {
        content: post.as_ref().map(PreviewPost::view),
    })
}

struct PreviewPost {
    post: PublicPost,
    draft: bool,
    fragments: Option<Arc<Vec<ContentFragment>>>,
}

impl PreviewPost {
    async fn load(slug: &str) -> Option<Self> {
        let client = get_conn().await.ok()?;
        let post = posts::queries::fetch_preview_by_slug(&client, slug)
            .await
            .ok()??;
        let fragments = post
            .content_html
            .as_deref()
            .filter(|body| body.contains(r#"<pre data-runnable="true""#))
            .map(split_content_fragments_cached);
        Some(Self {
            draft: post.status != PostStatus::Published,
            post: post.into(),
            fragments,
        })
    }

    fn view(&self) -> PreviewView<'_> {
        PreviewView {
            article: Article::new(&self.post, false),
            edit: Route::WriteEdit { id: self.post.id }.to_string(),
            public: Route::PostDetail {
                slug: self.post.slug.clone(),
            }
            .to_string(),
            fragment: format!(
                "/admin/fragments/preview/{}",
                crate::routes::seg(&self.post.slug)
            ),
            draft: self.draft,
            html: self.post.content_html.as_deref().unwrap_or_default(),
            sections: self
                .fragments
                .as_ref()
                .map(|fragments| body_sections(fragments)),
        }
    }
}

struct PreviewView<'a> {
    article: Article<'a>,
    edit: String,
    public: String,
    fragment: String,
    draft: bool,
    html: &'a str,
    sections: Option<Vec<BodySection<'a>>>,
}

struct PreviewAssets {
    highlight: Option<String>,
    katex: Option<String>,
    runner_css: Option<String>,
    enhance: String,
    lightbox_css: String,
    lightbox_js: String,
    runner: Option<String>,
}

impl PreviewAssets {
    fn new(view: &PreviewView<'_>) -> Self {
        let styles = MarkdownStyles::for_html(view.html);
        Self {
            highlight: styles.highlight_css(),
            katex: styles.katex_css(),
            runner_css: view
                .sections
                .is_some()
                .then(|| static_assets::url(static_assets::RUNNER_CSS)),
            enhance: static_assets::url(static_assets::ENHANCE_JS),
            lightbox_css: static_assets::url(static_assets::LIGHTBOX_CSS),
            lightbox_js: static_assets::url(static_assets::LIGHTBOX_JS),
            runner: view
                .sections
                .is_some()
                .then(|| static_assets::url(static_assets::ARTICLE_RUNNER_JS)),
        }
    }
}

#[derive(Template)]
#[template(path = "admin/posts/admin_preview.html")]
struct PreviewDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    body: PreviewBody<'a>,
    assets: Option<PreviewAssets>,
    script: String,
}

#[derive(Template)]
#[template(path = "admin/posts/admin_preview_body.html")]
struct PreviewBody<'a> {
    content: Option<PreviewView<'a>>,
}
