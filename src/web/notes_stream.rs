//! 前台笔记流的首屏与分页片段。

use askama::Template;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;

use crate::api::error::AppError;
use crate::api::settings;
use crate::cache;
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::post::post_content::{split_content_fragments_cached, ContentFragment};
use crate::models::note::{
    Note, NoteFilter, NoteKind, NotePage, NoteStats, Notebook, NOTES_PER_PAGE,
};
use crate::models::share::ShareContext;
use crate::notes::store::{self, Access};
use crate::routes::Route;
use crate::static_assets;
use crate::utils::time::{hm, md};

use super::article::{body_sections_with_prefix, BodySection};
use super::{note_reader::viewer, public::PublicShell, render, Document};

const STREAM_FRAGMENT: &str = "/api/notes/stream-html";

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/notes", get(page))
        .route(STREAM_FRAGMENT, get(fragment))
        .route("/api/notes/{id}/stream-card-html", get(card_fragment))
}

async fn page(
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let path = uri
        .path_and_query()
        .map_or(uri.path(), |route| route.as_str());
    let filter = StreamQuery::default().filter();
    let (data, books, stats, owner, settings) = tokio::join!(
        store::list(Access::Public, filter.clone()),
        cache::public_notebooks(),
        cache::note_stats(),
        viewer(&headers),
        settings::get_site_settings(),
    );
    let books = books.unwrap_or_default();
    let stats = stats.ok();
    let fragments = data.as_ref().ok().map(note_fragments).unwrap_or_default();
    let rows = StreamRows::new(&data, &fragments, &books, &filter, owner.is_some());
    let doc = Document::new("笔记 · Yggdrasil", path);
    let shell = PublicShell::new(
        &doc,
        share.map(|Extension(value)| value).unwrap_or_default(),
        settings.unwrap_or_default().github_url,
    );
    let assets = StreamAssets::new(&rows, owner.is_some());
    render(&StreamPage {
        doc,
        shell,
        rows,
        books: &books,
        stats,
        owner,
        assets,
    })
}

#[derive(Default, Deserialize)]
struct StreamQuery {
    query: Option<String>,
    kind: Option<NoteKind>,
    tag: Option<String>,
    page: Option<i32>,
}

impl StreamQuery {
    fn filter(self) -> NoteFilter {
        NoteFilter {
            query: self.query.unwrap_or_default(),
            kind: self.kind,
            tag: self.tag.unwrap_or_default(),
            page: self.page.unwrap_or(1).clamp(1, 100_000),
            ..NoteFilter::default()
        }
    }
}

async fn fragment(Query(query): Query<StreamQuery>, headers: HeaderMap) -> Response {
    let filter = query.filter();
    let (data, books, owner) = tokio::join!(
        store::list(Access::Public, filter.clone()),
        cache::public_notebooks(),
        viewer(&headers),
    );
    let response = if filter.page > 1 && data.is_err() {
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    } else {
        let books = books.unwrap_or_default();
        let fragments = data.as_ref().ok().map(note_fragments).unwrap_or_default();
        render(&StreamRows::new(
            &data,
            &fragments,
            &books,
            &filter,
            owner.is_some(),
        ))
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

async fn card_fragment(
    Path(id): Path<i32>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
) -> Response {
    let filter = query.filter();
    let (note, books, owner) = tokio::join!(
        store::get(Access::Public, Some(id), None, None),
        cache::public_notebooks(),
        viewer(&headers),
    );
    let result = note.map(|note| NotePage {
        notes: vec![note],
        total: 1,
    });
    let response = match &result {
        Ok(data) => {
            let fragments = note_fragments(data);
            let books = books.unwrap_or_default();
            render(&StreamRows::new(
                &result,
                &fragments,
                &books,
                &filter,
                owner.is_some(),
            ))
        }
        Err(AppError::NotFound(_)) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Template)]
#[template(path = "pages/notes/notes_stream.html")]
struct StreamPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    rows: StreamRows<'a>,
    books: &'a [Notebook],
    stats: Option<NoteStats>,
    owner: Option<i32>,
    assets: StreamAssets,
}

impl StreamPage<'_> {
    fn kinds(&self) -> [(&'static str, &'static str, Option<i64>); 3] {
        let stats = self.stats.as_ref();
        [
            ("", "全部", stats.map(NoteStats::total)),
            ("moment", "随记", stats.map(|value| value.moments)),
            ("topic", "主题笔记", stats.map(|value| value.topics)),
        ]
    }

    fn tags(&self) -> &[(String, i64)] {
        self.stats
            .as_ref()
            .map_or(&[], |stats| &stats.tags[..stats.tags.len().min(8)])
    }
}

struct StreamAssets {
    notes_css: String,
    script: String,
    enhance: Option<String>,
    lightbox_js: Option<String>,
    lightbox_css: Option<String>,
    highlight: Option<String>,
    katex: Option<String>,
    runner: Option<String>,
    runner_css: Option<String>,
    owner: Option<String>,
    admin_css: Option<String>,
    versions: String,
}

impl StreamAssets {
    fn new(rows: &StreamRows<'_>, owner: bool) -> Self {
        Self {
            notes_css: static_assets::url(static_assets::NOTES_CSS),
            script: static_assets::url(static_assets::NOTES_STREAM_JS),
            enhance: rows
                .enhanced
                .then(|| static_assets::url(static_assets::ENHANCE_JS)),
            lightbox_js: rows
                .enhanced
                .then(|| static_assets::url(static_assets::LIGHTBOX_JS)),
            lightbox_css: rows
                .enhanced
                .then(|| static_assets::url(static_assets::LIGHTBOX_CSS)),
            highlight: rows
                .highlight
                .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
            katex: rows
                .katex
                .then(|| static_assets::url(static_assets::KATEX_CSS)),
            runner: rows
                .runnable
                .then(|| static_assets::url(static_assets::ARTICLE_RUNNER_JS)),
            runner_css: rows
                .runnable
                .then(|| static_assets::url(static_assets::RUNNER_CSS)),
            owner: owner.then(|| static_assets::url(static_assets::NOTES_STREAM_OWNER_JS)),
            admin_css: owner.then(|| static_assets::url(static_assets::ADMIN_CSS)),
            versions: static_assets::versions_json(),
        }
    }
}

type Fragments = Option<std::sync::Arc<Vec<ContentFragment>>>;

fn note_fragments(data: &NotePage) -> Vec<Fragments> {
    data.notes
        .iter()
        .map(|note| {
            note.content_html
                .contains(r#"<pre data-runnable="true""#)
                .then(|| split_content_fragments_cached(&note.content_html))
        })
        .collect()
}

#[derive(Template)]
#[template(path = "pages/notes/notes_stream_rows.html")]
struct StreamRows<'a> {
    days: Vec<StreamDay<'a>>,
    filtered: bool,
    failed: bool,
    has_more: bool,
    next_page: i32,
    owner: bool,
    highlight: bool,
    katex: bool,
    enhanced: bool,
    runnable: bool,
}

impl<'a> StreamRows<'a> {
    fn new(
        data: &'a Result<NotePage, AppError>,
        fragments: &'a [Fragments],
        books: &'a [Notebook],
        filter: &NoteFilter,
        owner: bool,
    ) -> Self {
        let mut days: Vec<StreamDay<'a>> = Vec::new();
        let mut styles = MarkdownStyles::default();
        let mut enhanced = false;
        let mut runnable = false;
        let has_more = data
            .as_ref()
            .is_ok_and(|page| i64::from(filter.page) * i64::from(NOTES_PER_PAGE) < page.total);
        if let Ok(data) = data {
            for (note, fragments) in data.notes.iter().zip(fragments) {
                let date = note.updated_at.date_naive();
                let card = NoteCard::new(note, books, fragments, &filter.tag);
                if note.kind == NoteKind::Moment && !note.content_html.is_empty() {
                    enhanced = true;
                    styles.include(MarkdownStyles::for_html(&note.content_html));
                    runnable |= fragments.is_some();
                }
                match days.last_mut() {
                    Some(day) if day.date == date => day.notes.push(card),
                    _ => days.push(StreamDay {
                        date,
                        label: md(&date, '.'),
                        notes: vec![card],
                    }),
                }
            }
        }
        Self {
            days,
            filtered: filter.kind.is_some() || !filter.query.is_empty() || !filter.tag.is_empty(),
            failed: data.is_err(),
            has_more,
            next_page: filter.page + 1,
            owner,
            highlight: styles.highlight,
            katex: styles.katex,
            enhanced,
            runnable,
        }
    }
}

struct StreamDay<'a> {
    date: NaiveDate,
    label: String,
    notes: Vec<NoteCard<'a>>,
}

struct NoteCard<'a> {
    note: &'a Note,
    topic: bool,
    href: String,
    title: String,
    book: Option<&'a str>,
    time: String,
    datetime: String,
    meta: String,
    tags: Vec<(&'a str, bool)>,
    body: Option<Vec<BodySection<'a>>>,
}

impl<'a> NoteCard<'a> {
    fn new(
        note: &'a Note,
        books: &'a [Notebook],
        fragments: &'a Fragments,
        active_tag: &str,
    ) -> Self {
        let date: DateTime<Utc> = note.updated_at;
        let updated = md(&date, '.');
        let topic = note.kind == NoteKind::Topic;
        let book = note
            .notebook_ids
            .iter()
            .find_map(|id| books.iter().find(|book| book.id == *id));
        let book_id = if topic {
            book.map(|book| book.id)
        } else {
            note.notebook_ids.first().copied()
        };
        Self {
            note,
            topic,
            href: Route::NoteDetail {
                slug: note.slug.clone(),
                book: book_id.map(|id| id.to_string()).unwrap_or_default(),
            }
            .to_string(),
            title: if topic {
                note.display_title()
            } else {
                note.title.clone()
            },
            book: book.map(|book| book.title.as_str()),
            time: hm(&date),
            datetime: date.to_rfc3339(),
            meta: if note.sections > 0 {
                format!("{} 节 · 更新于 {updated}", note.sections)
            } else {
                format!("更新于 {updated}")
            },
            tags: note
                .tags
                .iter()
                .map(|tag| (tag.as_str(), tag == active_tag))
                .collect(),
            body: fragments.as_deref().map(|sections| {
                let prefix = format!("note-{}", note.id);
                body_sections_with_prefix(sections, Some(&prefix))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_runnable_blocks_use_unique_ids_per_note() {
        let now = Utc::now();
        let runnable_html = r#"<p>代码</p><pre data-runnable="true" data-lang="python" data-overrides="" data-source="print(1)"><code class="language-python">print(1)</code></pre>"#;
        let make_note = |id: i32| Note {
            id,
            slug: format!("note-{id}"),
            version: 1,
            kind: NoteKind::Moment,
            title: format!("随记 {id}"),
            content_md: String::new(),
            content_html: runnable_html.into(),
            toc_html: String::new(),
            summary: String::new(),
            tags: Vec::new(),
            created_at: now,
            updated_at: now,
            published_at: Some(now),
            published_version: Some(1),
            knowledge_version: None,
            deleted_at: None,
            notebook_ids: Vec::new(),
            sections: 0,
        };
        let data = Ok(NotePage {
            notes: vec![make_note(11), make_note(22)],
            total: 2,
        });
        let fragments = data.as_ref().ok().map(note_fragments).unwrap_or_default();
        let filter = NoteFilter::default();
        let html = StreamRows::new(&data, &fragments, &[], &filter, false)
            .render()
            .unwrap();
        assert!(html.contains(r#"id="code-runner-note-11-1""#));
        assert!(html.contains(r#"id="code-runner-note-22-1""#));
        assert!(html.contains(r#"id="code-menu-note-11-1""#));
        assert!(html.contains(r#"id="code-menu-note-22-1""#));
    }
}
