//! 笔记编辑器的初始工作稿和设置由管理员页面直出，预览按需渲染。

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::Serialize;

use crate::api::admin_stats;
use crate::api::error::AppError;
use crate::api::notes::store::{self, Access, OwnerNotebookOption};
use crate::components::admin_layout::AdminPage;
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::post::post_content::split_content_fragments_cached;
use crate::models::note::{Note, NoteRevision};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{md, ymd};
use crate::web::article::{body_sections, BodySection};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn new_page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    document(uri, user, None).await
}

pub(super) async fn edit_page(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    Path(id): Path<String>,
) -> Response {
    document(uri, user, Some(id.parse().unwrap_or_default())).await
}

async fn document(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    id: Option<i32>,
) -> Response {
    let page = if id.is_some() {
        AdminPage::EditNote
    } else {
        AdminPage::NewNote
    };
    let Some(Extension(user)) = user else {
        return auth_error(uri, page);
    };
    let path = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (frame, counts) = tokio::join!(
        EditorFrame::load(user.id, id),
        admin_stats::load_admin_nav_counts()
    );
    render(&EditorDocument {
        doc: Document::new("Yggdrasil Blog", path),
        shell: AdminShell::new(page, Some(&user), counts.ok()),
        script: static_assets::url(static_assets::ADMIN_NOTE_EDITOR_JS),
        frame,
    })
}

pub(super) async fn fragment(
    user: Option<Extension<SessionUser>>,
    Path(id): Path<i32>,
) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    render(&EditorFrame::load(user.id, Some(id)).await)
}

pub(super) async fn preview(user: Option<Extension<SessionUser>>, Path(id): Path<i32>) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let note = match store::get(Access::Owner(user.id), Some(id), None, None).await {
        Ok(note) => note,
        Err(AppError::NotFound(_)) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let styles = MarkdownStyles::for_html(&note.content_html);
    let runnable = note.content_html.contains(r#"<pre data-runnable="true""#);
    let fragments = runnable.then(|| split_content_fragments_cached(&note.content_html));
    let created = note.created_at;
    let updated = note.updated_at;
    render(&Preview {
        title: note.display_title(),
        date: ymd(&created, '.'),
        updated: (created.date_naive() != updated.date_naive()).then(|| md(&updated, '.')),
        sections: fragments.as_ref().map(|parts| body_sections(parts)),
        html: &note.content_html,
        note: &note,
        highlight: styles.highlight,
        katex: styles.katex,
        runnable,
    })
}

#[derive(Template)]
#[template(path = "admin/notes/admin_note_edit.html")]
struct EditorDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    script: String,
    frame: EditorFrame,
}

#[derive(Template)]
#[template(path = "admin/notes/admin_note_edit_frame.html")]
struct EditorFrame {
    initial: Option<Initial>,
    retry: Option<String>,
}

impl EditorFrame {
    async fn load(owner: i32, id: Option<i32>) -> Self {
        let (note, books, history) = tokio::join!(
            async {
                match id {
                    Some(id) => store::get_editable_note(owner, id).await.map(Some),
                    None => Ok(None),
                }
            },
            store::owner_notebook_options(owner),
            async {
                match id {
                    Some(id) => store::history(owner, id).await,
                    None => Ok(Vec::new()),
                }
            },
        );
        match note {
            Ok(note) => {
                let history = history.ok().map(|mut revisions| {
                    if let Some(note) = &note {
                        revisions.retain(|revision| revision.version <= note.version);
                    }
                    revisions
                });
                Self {
                    initial: Some(Initial {
                        owner,
                        note,
                        books: books.ok(),
                        history,
                    }),
                    retry: None,
                }
            }
            Err(error) => Self {
                initial: None,
                retry: id
                    .filter(|_| !matches!(error, AppError::NotFound(_)))
                    .map(|id| format!("/admin/fragments/notes/edit/{id}")),
            },
        }
    }
}

#[derive(Serialize)]
struct Initial {
    owner: i32,
    note: Option<Note>,
    books: Option<Vec<OwnerNotebookOption>>,
    history: Option<Vec<NoteRevision>>,
}

impl Initial {
    fn json(&self) -> String {
        serde_json::to_string(self).expect("笔记初始数据可以序列化")
    }
}

#[derive(Template)]
#[template(path = "admin/notes/admin_note_preview.html")]
struct Preview<'a> {
    title: String,
    date: String,
    updated: Option<String>,
    sections: Option<Vec<BodySection<'a>>>,
    html: &'a str,
    note: &'a Note,
    highlight: bool,
    katex: bool,
    runnable: bool,
}
