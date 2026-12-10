//! 数据和模板供公开笔记阅读与发布后的局部重绘共用。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};

use crate::api::{auth, error::AppError, settings};
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::post::post_content::{split_content_fragments_cached, ContentFragment};
use crate::models::note::NoteContext;
use crate::models::public_note::PublicNote;
use crate::models::share::ShareContext;
use crate::notes::store;
use crate::routes::{match_route, Route, RouteTarget};
use crate::static_assets;
use crate::utils::time::{md, ymd};

use super::article::{body_sections, BodySection};
use super::{not_found, public::PublicShell, render, Document};

const FRAGMENT: &str = "/api/notes/{slug}/reader-html";

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/notes/{slug}", get(page))
        .route(FRAGMENT, get(fragment))
}

async fn page(
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let route = uri
        .path_and_query()
        .map_or(uri.path(), |route| route.as_str());
    let Some(RouteTarget::Note { slug, book }) = match_route(route) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let share = share.map(|Extension(value)| value).unwrap_or_default();
    let (note, context, owner, settings) = tokio::join!(
        store::get_public(&slug),
        store::context(&slug, book.and_then(|book| book.parse::<i32>().ok())),
        viewer(&headers),
        settings::get_site_settings(),
    );
    let github = settings
        .map(|settings| settings.github_url)
        .unwrap_or_default();
    match note {
        Ok(note) => {
            let context = context.ok().flatten();
            let runnable = runnable_fragments(&note);
            let reading = Reading::new(
                &note,
                context.as_ref(),
                runnable.as_deref().map(Vec::as_slice),
                owner,
            );
            let title = format!("{} · 笔记", reading.title);
            let doc = Document::new(&title, route);
            let shell = PublicShell::new(&doc, share, github);
            let assets = ReaderAssets::new(&note, owner.is_some(), runnable.is_some());
            render(&ReaderPage {
                doc,
                shell,
                reading,
                assets,
            })
        }
        Err(AppError::NotFound(_)) => not_found::page(route, Some(share)).await,
        Err(_) => super::public::load_failed(route, share, github),
    }
}

pub(super) async fn viewer(headers: &HeaderMap) -> Option<i32> {
    auth::admin_user_request(Some(headers))
        .await
        .ok()
        .map(|viewer| viewer.id)
}

fn runnable_fragments(note: &PublicNote) -> Option<std::sync::Arc<Vec<ContentFragment>>> {
    note.content_html
        .contains(r#"<pre data-runnable="true""#)
        .then(|| split_content_fragments_cached(&note.content_html))
}

async fn fragment(OriginalUri(uri): OriginalUri, headers: HeaderMap) -> Response {
    let Some(segment) = uri
        .path()
        .strip_prefix("/api/notes/")
        .and_then(|rest| rest.strip_suffix("/reader-html"))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let route = format!("/notes/{segment}?{}", uri.query().unwrap_or_default());
    let Some(RouteTarget::Note { slug, book }) = match_route(&route) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (note, context, owner) = tokio::join!(
        store::get_public(&slug),
        store::context(&slug, book.and_then(|book| book.parse::<i32>().ok())),
        viewer(&headers),
    );
    let response = match note {
        Ok(note) => {
            let context = context.ok().flatten();
            let runnable = runnable_fragments(&note);
            render(&Reading::new(
                &note,
                context.as_ref(),
                runnable.as_deref().map(Vec::as_slice),
                owner,
            ))
        }
        Err(AppError::NotFound(_)) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Template)]
#[template(path = "pages/notes/note_reader.html")]
struct ReaderPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    reading: Reading<'a>,
    assets: ReaderAssets,
}

struct ReaderAssets {
    notes_css: String,
    enhance: String,
    lightbox_js: String,
    lightbox_css: String,
    highlight: Option<String>,
    katex: Option<String>,
    runner: Option<String>,
    runner_css: Option<String>,
    versions: Option<String>,
    editor: Option<String>,
    editor_css: Option<String>,
}

impl ReaderAssets {
    fn new(note: &PublicNote, owner: bool, runner: bool) -> Self {
        let styles = MarkdownStyles::for_html(&note.content_html);
        Self {
            notes_css: static_assets::url(static_assets::NOTES_CSS),
            enhance: static_assets::url(static_assets::ENHANCE_JS),
            lightbox_js: static_assets::url(static_assets::LIGHTBOX_JS),
            lightbox_css: static_assets::url(static_assets::LIGHTBOX_CSS),
            highlight: styles
                .highlight
                .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
            katex: styles
                .katex
                .then(|| static_assets::url(static_assets::KATEX_CSS)),
            runner: runner.then(|| static_assets::url(static_assets::ARTICLE_RUNNER_JS)),
            runner_css: runner.then(|| static_assets::url(static_assets::RUNNER_CSS)),
            versions: (owner || runner).then(static_assets::versions_json),
            editor: owner.then(|| static_assets::url(static_assets::NOTE_READER_JS)),
            editor_css: owner.then(|| static_assets::url(static_assets::ADMIN_CSS)),
        }
    }
}

#[derive(Template)]
#[template(path = "pages/notes/note_reader_view.html")]
struct Reading<'a> {
    note: &'a PublicNote,
    title: String,
    created: String,
    updated: Option<String>,
    directory: Option<Directory<'a>>,
    sections: Option<Vec<BodySection<'a>>>,
    owner: Option<i32>,
}

impl<'a> Reading<'a> {
    fn new(
        note: &'a PublicNote,
        context: Option<&'a NoteContext>,
        fragments: Option<&'a [ContentFragment]>,
        owner: Option<i32>,
    ) -> Self {
        Self {
            note,
            title: note.display_title(),
            created: ymd(&note.created_at, '.'),
            updated: (note.updated_at.date_naive() != note.created_at.date_naive())
                .then(|| md(&note.updated_at, '.')),
            directory: context.map(|context| Directory::new(context, &note.slug)),
            sections: fragments.map(body_sections),
            owner,
        }
    }
}

struct Directory<'a> {
    context: &'a NoteContext,
    url: String,
    items: Vec<DirectoryLink<'a>>,
    previous: Option<DirectoryLink<'a>>,
    next: Option<DirectoryLink<'a>>,
}

impl<'a> Directory<'a> {
    fn new(context: &'a NoteContext, current: &str) -> Self {
        let id = context.notebook.id;
        let book = id.to_string();
        let link = |index: usize, entry: &'a crate::models::note::NoteLink| DirectoryLink {
            href: Route::NoteDetail {
                slug: entry.slug.clone(),
                book: book.clone(),
            }
            .to_string(),
            title: &entry.title,
            number: format!("{index:02}"),
            selected: entry.slug == current,
        };
        Self {
            context,
            url: Route::NotebookDetail { id }.to_string(),
            items: context
                .siblings
                .iter()
                .enumerate()
                .map(|(index, entry)| link(index + 1, entry))
                .collect(),
            previous: context
                .prev
                .as_ref()
                .map(|prev| link(context.position - 1, prev)),
            next: context
                .next
                .as_ref()
                .map(|next| link(context.position + 1, next)),
        }
    }
}

struct DirectoryLink<'a> {
    href: String,
    title: &'a str,
    number: String,
    selected: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::note::{NoteKind, NoteLink, Notebook};

    #[test]
    fn reader_preserves_book_links_and_only_shows_editing_to_the_owner() {
        let now = chrono::Utc::now();
        let note = PublicNote {
            id: 4,
            slug: "读书笔记".into(),
            version: 3,
            kind: NoteKind::Topic,
            title: "读书 <标题>".into(),
            content_html: "<p>正文</p>".into(),
            toc_html: r##"<ul><li><a href="#toc">目录</a></li></ul>"##.into(),
            summary: String::new(),
            tags: vec!["读书".into()],
            sections: 1,
            created_at: now,
            updated_at: now,
        };
        let context = NoteContext {
            notebook: Notebook {
                id: 7,
                title: "阅读目录".into(),
                ..Notebook::default()
            },
            position: 1,
            total: 2,
            prev: None,
            next: Some(NoteLink {
                slug: "下一篇".into(),
                title: "下一篇".into(),
            }),
            siblings: vec![NoteLink {
                slug: note.slug.clone(),
                title: note.title.clone(),
            }],
        };
        let anonymous = Reading::new(&note, Some(&context), None, None)
            .render()
            .unwrap();
        assert!(anonymous.contains("读书 &#60;标题&#62;"));
        assert!(anonymous.contains(r#"href="/notes/%E4%B8%8B%E4%B8%80%E7%AF%87?book=7""#));
        assert_eq!(anonymous.matches(r#"aria-current="page""#).count(), 2);
        assert_eq!(anonymous.matches(r#"id="note-rail-toc""#).count(), 1);
        assert!(anonymous.contains("<p>正文</p>"));
        assert!(!anonymous.contains("data-note-edit"));
        let owner = Reading::new(&note, Some(&context), None, Some(1))
            .render()
            .unwrap();
        assert!(owner.contains(r#"data-note-owner="1""#));
        assert!(owner.contains("data-note-edit"));
    }
}
