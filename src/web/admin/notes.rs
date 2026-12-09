//! 笔记管理列表在数据库中按会话用户筛选工作稿和笔记本。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use chrono::{DateTime, Datelike, FixedOffset};
use serde::Deserialize;

use crate::api::admin_stats;
use crate::api::notes::store::{self, OwnerNoteRow};
use crate::components::admin_layout::AdminPage;
use crate::models::note::{NoteFilter, NoteKind, NOTES_PER_PAGE};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{hm, md, to_local, ymd};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::AdminNotes);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (rows, books, counts) = tokio::join!(
        Rows::load(
            user.id,
            NoteFilter {
                page: 1,
                ..NoteFilter::default()
            }
        ),
        store::owner_notebook_options(user.id),
        admin_stats::load_admin_nav_counts(),
    );
    let books = std::iter::once((String::new(), "笔记本".to_owned()))
        .chain(
            books
                .unwrap_or_default()
                .into_iter()
                .map(|book| (book.id.to_string(), book.title)),
        )
        .collect();
    render(&NotesDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::AdminNotes, Some(&user), counts.ok()),
        script: static_assets::url(static_assets::ADMIN_NOTES_JS),
        owner: user.id,
        rows,
        books,
    })
}

#[derive(Deserialize)]
pub(super) struct ListQuery {
    q: Option<String>,
    kind: Option<NoteKind>,
    book: Option<i32>,
    published: Option<bool>,
    knowledge: Option<bool>,
    trash: Option<bool>,
    page: Option<i32>,
}

pub(super) async fn fragment(
    user: Option<Extension<SessionUser>>,
    Query(query): Query<ListQuery>,
) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    render(
        &Rows::load(
            user.id,
            NoteFilter {
                query: query.q.unwrap_or_default(),
                kind: query.kind,
                notebook_id: query.book,
                published: query.published,
                knowledge: query.knowledge,
                trash: query.trash.unwrap_or(false),
                page: query.page.unwrap_or(1).clamp(1, 100_000),
                ..NoteFilter::default()
            },
        )
        .await,
    )
}

#[derive(Template)]
#[template(path = "admin/notes/admin_notes.html")]
struct NotesDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    script: String,
    owner: i32,
    rows: Rows,
    books: Vec<(String, String)>,
}

#[derive(Template)]
#[template(path = "admin/notes/admin_notes_rows.html")]
struct Rows {
    page: i32,
    pages: i32,
    total: i64,
    filtered: bool,
    trash: bool,
    failed: bool,
    rows: Vec<DisplayRow>,
}

impl Rows {
    async fn load(owner: i32, mut filter: NoteFilter) -> Self {
        let filtered = !filter.query.is_empty()
            || filter.published.is_some()
            || filter.knowledge.is_some()
            || filter.notebook_id.is_some();
        let mut out = Self {
            page: filter.page,
            pages: 1,
            total: 0,
            filtered,
            trash: filter.trash,
            failed: false,
            rows: Vec::new(),
        };
        let Some((mut notes, total)) = store::owner_note_rows(owner, &filter).await.ok() else {
            out.failed = true;
            return out;
        };
        out.total = total;
        out.pages = ((total + i64::from(NOTES_PER_PAGE) - 1) / i64::from(NOTES_PER_PAGE))
            .clamp(1, 100_000) as i32;
        if out.page > out.pages && notes.is_empty() {
            out.page = out.pages;
            if total > 0 {
                filter.page = out.page;
                match store::owner_note_rows(owner, &filter).await {
                    Ok((loaded, _)) => notes = loaded,
                    Err(_) => out.failed = true,
                }
            }
        }
        let now = crate::utils::time::local_now();
        out.rows = notes
            .into_iter()
            .map(|note| DisplayRow::new(note, now))
            .collect();
        out
    }

    fn range(&self) -> String {
        if self.pages <= 1 {
            format!("共 {} 条", self.total)
        } else {
            let per_page = i64::from(NOTES_PER_PAGE);
            let first = i64::from(self.page - 1) * per_page + 1;
            let last = (i64::from(self.page) * per_page).min(self.total);
            format!("第 {first}–{last} 条，共 {} 条", self.total)
        }
    }
}

struct DisplayRow {
    note: OwnerNoteRow,
    label: String,
    date: String,
    tags: String,
}

impl DisplayRow {
    fn new(note: OwnerNoteRow, now: DateTime<FixedOffset>) -> Self {
        Self {
            label: format!("选择笔记「{}」", note.title),
            date: note.deleted_at.map_or_else(
                || short_when(to_local(note.updated_at), now),
                |date| format!("删除于 {}", ymd(&to_local(date), '-')),
            ),
            tags: note
                .tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
            note,
        }
    }

    fn glyph(&self) -> &'static str {
        match self.note.kind {
            NoteKind::Moment => "记",
            NoteKind::Topic => "题",
        }
    }

    fn ahead(&self) -> bool {
        self.note
            .published_version
            .is_some_and(|v| v < self.note.version)
    }
}

/// 当天只写时刻，今年写月日，更早写完整日期。
fn short_when(at: DateTime<FixedOffset>, now: DateTime<FixedOffset>) -> String {
    if at.date_naive() == now.date_naive() {
        hm(&at)
    } else if at.year() == now.year() {
        md(&at, '-')
    } else {
        ymd(&at, '-')
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<FixedOffset> {
        FixedOffset::east_opt(8 * 3600)
            .unwrap()
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
    }

    #[test]
    fn short_when_shortens_recent_dates() {
        let now = at(2026, 10, 21, 16, 0);
        assert_eq!(short_when(at(2026, 10, 21, 9, 5), now), "09:05");
        assert_eq!(short_when(at(2026, 10, 12, 9, 5), now), "10-12");
        assert_eq!(short_when(at(2025, 12, 31, 9, 5), now), "2025-12-31");
    }
}
