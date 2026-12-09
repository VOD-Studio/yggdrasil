//! 笔记本管理直出列表与当前目录，选择其他笔记本时只更新相应局部。

use askama::Template;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::Deserialize;

use crate::api::admin_stats;
use crate::api::notes::store::{self, Access};
use crate::components::admin_layout::AdminPage;
use crate::models::note::{Notebook, NotebookEntry};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::AdminNotebooks);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (grid, counts) = tokio::join!(
        Grid::load(user.id, GridQuery::default()),
        admin_stats::load_admin_nav_counts(),
    );
    render(&NotebookDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::AdminNotebooks, Some(&user), counts.ok()),
        script: static_assets::url(static_assets::ADMIN_NOTEBOOKS_JS),
        grid,
        create: Editor {
            book: None,
            new: true,
            order: None,
        },
    })
}

pub(super) async fn grid(
    user: Option<Extension<SessionUser>>,
    Query(query): Query<GridQuery>,
) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    render(&Grid::load(user.id, query).await)
}

pub(super) async fn editor(user: Option<Extension<SessionUser>>, Path(id): Path<i32>) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let (book, order) = tokio::join!(
        store::owner_notebook(user.id, id),
        store::notebook_order(user.id, id),
    );
    match book {
        Ok(Some(book)) => render(&Editor {
            book: Some(book),
            new: false,
            order: order.ok(),
        }),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[derive(Default, Deserialize)]
pub(super) struct GridQuery {
    archived: Option<bool>,
    selected: Option<i32>,
}

#[derive(Template)]
#[template(path = "admin/notes/admin_notebooks.html")]
struct NotebookDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    script: String,
    grid: Grid,
    create: Editor,
}

#[derive(Template)]
#[template(path = "admin/notes/admin_notebooks_grid.html")]
struct Grid {
    all: Vec<Notebook>,
    active: usize,
    archived: bool,
    failed: bool,
    shown: usize,
    editor: Editor,
}

impl Grid {
    async fn load(owner: i32, query: GridQuery) -> Self {
        let archived = query.archived.unwrap_or(false);
        let all = store::notebooks(Access::Owner(owner)).await;
        let failed = all.is_err();
        let all = all.unwrap_or_default();
        let active = all.iter().filter(|book| book.archived_at.is_none()).count();
        let mut shown = all
            .iter()
            .filter(|book| book.archived_at.is_some() == archived);
        let first = shown.next();
        let choice = first
            .filter(|book| Some(book.id) == query.selected)
            .or_else(|| shown.find(|book| Some(book.id) == query.selected))
            .or(first)
            .cloned();
        let order = if let Some(book) = &choice {
            store::notebook_order(owner, book.id).await.ok()
        } else {
            None
        };
        Self {
            shown: if archived { all.len() - active } else { active },
            all,
            active,
            archived,
            failed,
            editor: Editor {
                book: choice,
                new: false,
                order,
            },
        }
    }

    fn archived_count(&self) -> usize {
        self.all.len() - self.active
    }

    fn selected(&self, id: &i32) -> bool {
        self.editor.book.as_ref().is_some_and(|book| book.id == *id)
    }
}

#[derive(Template)]
#[template(path = "admin/notes/admin_notebook_editor.html")]
struct Editor {
    book: Option<Notebook>,
    new: bool,
    order: Option<Vec<NotebookEntry>>,
}

impl Editor {
    fn title(&self) -> &str {
        self.book.as_ref().map_or("", |book| book.title.as_str())
    }

    fn description(&self) -> &str {
        self.book
            .as_ref()
            .map_or("", |book| book.description.as_str())
    }

    fn public(&self) -> bool {
        self.book.as_ref().is_some_and(|book| book.is_public)
    }

    fn archived(&self) -> bool {
        self.book
            .as_ref()
            .is_some_and(|book| book.archived_at.is_some())
    }

    fn order_empty(&self) -> bool {
        self.order.as_ref().is_some_and(Vec::is_empty)
    }
}
