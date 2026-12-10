//! 原生笔记本目录。直达与区块重试使用同一套模板。

use askama::Template;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};
use serde::Deserialize;

use crate::api::settings;
use crate::cache;
use crate::models::note::{display_title, NoteKind, Notebook, NotebookPageEntries};
use crate::models::share::ShareContext;
use crate::notes::store::{list_notebook_entries, notebook_entries_offset};
use crate::routes::Route;
use crate::static_assets;
use crate::utils::time::md;

use super::{not_found, public::PublicShell, render, Document};

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/notes/book/{id}", get(page))
        .route("/api/notes/book/{id}/catalog-html", get(catalog))
        .route("/api/notes/book/{id}/entries-html", get(entries))
}

async fn page(
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let route = uri
        .path_and_query()
        .map_or(uri.path(), |value| value.as_str());
    let share = share.map(|Extension(value)| value);
    let Ok(id) = id.parse::<i32>() else {
        return not_found::page(route, share).await;
    };
    let (catalog, settings) = tokio::join!(load_catalog(id, false), settings::get_site_settings());
    let title = catalog.title();
    let doc = Document::new(&title, route);
    let shell = PublicShell::new(
        &doc,
        share.unwrap_or_default(),
        settings.map(|value| value.github_url).unwrap_or_default(),
    );
    render(&NotebookPage {
        doc,
        shell,
        notes_css: static_assets::url(static_assets::NOTES_CSS),
        script: catalog
            .catalog
            .interactive()
            .then(|| static_assets::url(static_assets::NOTEBOOK_JS)),
        catalog,
    })
}

async fn load_catalog(id: i32, entries_failed: bool) -> Catalog {
    let (books, entries) = tokio::join!(cache::public_notebooks(), async {
        if entries_failed {
            None
        } else {
            list_notebook_entries(id, 1).await.ok()
        }
    });
    let catalog = match books {
        Err(_) => CatalogState::Failed {
            entries_failed: entries.is_none(),
        },
        Ok(mut books) => match books.iter().position(|book| book.id == id) {
            None => CatalogState::Missing,
            Some(index) => CatalogState::Present {
                book: books.remove(index),
                others: books,
                listing: Listing::new(id, entries),
            },
        },
    };
    Catalog { id, catalog }
}

#[derive(Deserialize)]
struct CatalogQuery {
    #[serde(default)]
    entries_failed: bool,
}

async fn catalog(Path(id): Path<i32>, Query(query): Query<CatalogQuery>) -> Response {
    let result = load_catalog(id, query.entries_failed).await;
    let response = match result.catalog {
        CatalogState::Failed { .. } => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        _ => render(&result),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Deserialize)]
struct EntriesQuery {
    page: Option<i32>,
}

async fn entries(Path(id): Path<i32>, Query(query): Query<EntriesQuery>) -> Response {
    let page = query.page.unwrap_or(1).clamp(1, 100_000);
    let response = match list_notebook_entries(id, page).await {
        Ok(result) if page == 1 => render(&Listing::new(id, Some(result))),
        Ok(result) => render(&Rows::new(id, page, result)),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Template)]
#[template(path = "pages/notes/notebook.html")]
struct NotebookPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    notes_css: String,
    catalog: Catalog,
    script: Option<String>,
}

#[derive(Template)]
#[template(path = "pages/notes/notebook_catalog.html")]
struct Catalog {
    id: i32,
    catalog: CatalogState,
}

enum CatalogState {
    Failed {
        entries_failed: bool,
    },
    Missing,
    Present {
        book: Notebook,
        others: Vec<Notebook>,
        listing: Listing,
    },
}

impl CatalogState {
    fn interactive(&self) -> bool {
        match self {
            Self::Failed { .. } => true,
            Self::Missing => false,
            Self::Present { listing, .. } => listing.rows.as_ref().is_none_or(Rows::has_more),
        }
    }
}

impl Catalog {
    fn title(&self) -> String {
        match &self.catalog {
            CatalogState::Failed { .. } => "笔记本暂时没能加载 · Yggdrasil".into(),
            CatalogState::Missing => "笔记本不存在 · Yggdrasil".into(),
            CatalogState::Present { book, .. } => format!("{} · 笔记本", book.title),
        }
    }

    fn updated(&self, book: &Notebook) -> String {
        md(&book.updated_at, '.')
    }
}

#[derive(Template)]
#[template(path = "pages/notes/notebook_listing.html")]
struct Listing {
    rows: Option<Rows>,
}

impl Listing {
    fn new(id: i32, entries: Option<NotebookPageEntries>) -> Self {
        Self {
            rows: entries.map(|result| Rows::new(id, 1, result)),
        }
    }
}

#[derive(Template)]
#[template(path = "pages/notes/notebook_rows.html")]
struct Rows {
    entries: Vec<Entry>,
    total: i64,
}

impl Rows {
    fn new(id: i32, page: i32, result: NotebookPageEntries) -> Self {
        let offset = notebook_entries_offset(page) as usize;
        let book = id.to_string();
        let entries = result
            .notes
            .into_iter()
            .enumerate()
            .map(|(index, note)| {
                let updated = md(&note.updated_at, '.');
                let meta = match note.kind {
                    NoteKind::Topic if note.sections > 0 => {
                        format!("主题笔记 · {} 节 · 更新于 {updated}", note.sections)
                    }
                    NoteKind::Topic => format!("主题笔记 · 更新于 {updated}"),
                    NoteKind::Moment => format!("随记 · {updated}"),
                };
                let summary = (!note.summary.trim().is_empty() && !note.title.trim().is_empty())
                    .then(|| note.summary.clone());
                Entry {
                    number: format!("{:02}", offset + index + 1),
                    href: Route::NoteDetail {
                        slug: note.slug,
                        book: book.clone(),
                    }
                    .to_string(),
                    title: display_title(note.kind, &note.title, &note.summary),
                    summary,
                    meta,
                }
            })
            .collect();
        Self {
            entries,
            total: result.total,
        }
    }

    fn has_more(&self) -> bool {
        (self.entries.len() as i64) < self.total
    }
}

struct Entry {
    number: String,
    href: String,
    title: String,
    summary: Option<String>,
    meta: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::note::NotebookNote;

    #[test]
    fn notebook_rows_keep_numbers_titles_metadata_and_context() {
        let result = NotebookPageEntries {
            total: 21,
            notes: vec![NotebookNote {
                id: 5,
                slug: "n5".into(),
                kind: NoteKind::Moment,
                title: "标题".into(),
                summary: "摘要".into(),
                sections: 0,
                updated_at: "2026-10-15T09:00:00Z".parse().unwrap(),
            }],
        };
        let html = Rows::new(9, 2, result).render().unwrap();
        assert!(html.contains(r#"href="/notes/n5?book=9""#));
        assert!(html.contains(">21</span>"));
        assert!(html.contains("随记 · 10.15"));
        assert!(html.contains(r#"class="notebook-entry-summary">摘要"#));
    }
}
