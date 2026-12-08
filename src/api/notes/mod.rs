//! 笔记的浏览器入口。认证适配后，统一调用 store 的版本与发布规则。
#![allow(clippy::unused_unit, deprecated)]
use crate::api::error::ApiError;
use crate::models::note::*;
use crate::models::public_note::PublicNote;
use leptos::prelude::*;
#[cfg(feature = "server")]
pub mod attachments;
#[cfg(feature = "server")]
pub mod store;

#[cfg_attr(not(feature = "server"), server(ListNotes, endpoint = "list_notes", input = leptos::server_fn::codec::Json))]
pub async fn list_notes(filter: NoteFilter) -> Result<NotePage, ApiError> {
    Ok(store::list(store::Access::Public, filter).await?)
}

#[cfg_attr(not(feature = "server"), server(ListNotebookEntries, endpoint = "list_notebook_entries", input = leptos::server_fn::codec::Json))]
pub async fn list_notebook_entries(id: i32, page: i32) -> Result<NotebookPageEntries, ApiError> {
    Ok(store::list_notebook_entries(id, page).await?)
}

#[cfg_attr(not(feature = "server"), server(RecentPublicNotes, endpoint = "recent_public_notes", input = leptos::server_fn::codec::Json))]
pub async fn recent_public_notes() -> Result<Vec<RecentNote>, ApiError> {
    Ok(store::recent_public().await?)
}

#[cfg_attr(not(feature = "server"), server(GetNote, endpoint = "get_note", input = leptos::server_fn::codec::Json))]
pub async fn get_note(slug: String) -> Result<PublicNote, ApiError> {
    // 公开详情只返回阅读所需字段（P4.1）；编辑 Markdown 与内部版本号不出接口。
    // 后台编辑与 MCP 继续走 get_owned_note / store::get 的完整 Note 契约。
    Ok(store::get_public(&slug).await?)
}

#[cfg_attr(not(feature = "server"), server(NoteStatsSummary, endpoint = "note_stats", input = leptos::server_fn::codec::Json))]
pub async fn note_stats() -> Result<NoteStats, ApiError> {
    crate::cache::note_stats().await
}

/// 阅读页的笔记本上下文；`book` 来自 `?book=`，无效时忽略。
#[cfg_attr(not(feature = "server"), server(GetNoteContext, endpoint = "get_note_context", input = leptos::server_fn::codec::Json))]
pub async fn get_note_context(
    slug: String,
    book: Option<i32>,
) -> Result<Option<NoteContext>, ApiError> {
    Ok(store::context(&slug, book).await?)
}

#[cfg_attr(not(feature = "server"), server(ListNotebooks, endpoint = "list_notebooks", input = leptos::server_fn::codec::Json))]
pub async fn list_notebooks() -> Result<Vec<Notebook>, ApiError> {
    crate::cache::public_notebooks().await
}

#[server(ListOwnedNotes, endpoint = "list_owned_notes", input = leptos::server_fn::codec::Json)]
pub async fn list_owned_notes(filter: NoteFilter) -> Result<NotePage, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::list(store::Access::Owner(user.id), filter).await?)
}

#[server(GetOwnedNote, endpoint = "get_owned_note", input = leptos::server_fn::codec::Json)]
pub async fn get_owned_note(id: i32, version: Option<i32>) -> Result<Note, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::get(store::Access::Owner(user.id), Some(id), None, version).await?)
}

#[server(SaveNote, endpoint = "save_note", input = leptos::server_fn::codec::Json)]
pub async fn save_note(
    draft: NoteDraft,
    before_notebooks: Option<Vec<i32>>,
) -> Result<Note, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::save_with_notebooks(user.id, draft, None, before_notebooks).await?)
}

#[server(ActOnNote, endpoint = "act_on_note", input = leptos::server_fn::codec::Json)]
pub async fn act_on_note(
    id: i32,
    expected_version: i32,
    action: NoteAction,
) -> Result<Note, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::act(user.id, id, expected_version, action, None).await?)
}

#[server(BatchActOnNotes, endpoint = "batch_act_on_notes", input = leptos::server_fn::codec::Json)]
pub async fn batch_act_on_notes(
    targets: Vec<NoteBatchTarget>,
    action: NoteAction,
) -> Result<(), ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::batch_act(user.id, targets, action).await?)
}

#[server(NoteHistory, endpoint = "note_history", input = leptos::server_fn::codec::Json)]
pub async fn note_history(id: i32) -> Result<Vec<NoteRevision>, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::history(user.id, id).await?)
}

#[server(OwnedNotebooks, endpoint = "owned_notebooks", input = leptos::server_fn::codec::Json)]
pub async fn owned_notebooks() -> Result<Vec<Notebook>, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::notebooks(store::Access::Owner(user.id)).await?)
}

#[server(SaveNotebook, endpoint = "save_notebook", input = leptos::server_fn::codec::Json)]
pub async fn save_notebook(input: NotebookInput) -> Result<(), ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::save_notebook(user.id, input).await?)
}

#[server(NotebookCandidatesList, endpoint = "notebook_candidates", input = leptos::server_fn::codec::Json)]
pub async fn notebook_candidates(
    id: i32,
    query: String,
    page: i32,
    only_missing: bool,
) -> Result<NotebookCandidates, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::notebook_candidates(user.id, id, query, page, only_missing).await?)
}

#[server(AddNotebookNotes, endpoint = "add_notebook_notes", input = leptos::server_fn::codec::Json)]
pub async fn add_notebook_notes(
    id: i32,
    note_ids: Vec<i32>,
) -> Result<NotebookAddResult, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::add_notebook_notes(user.id, id, note_ids).await?)
}

#[server(ReorderNotebook, endpoint = "reorder_notebook", input = leptos::server_fn::codec::Json)]
pub async fn reorder_notebook(id: i32, note_ids: Vec<i32>) -> Result<(), ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::reorder(user.id, id, note_ids).await?)
}

#[server(ArchiveNotebook, endpoint = "archive_notebook", input = leptos::server_fn::codec::Json)]
pub async fn archive_notebook(id: i32, archived: bool) -> Result<(), ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::archive_notebook(user.id, id, archived).await?)
}

#[server(NotebookOrder, endpoint = "notebook_order", input = leptos::server_fn::codec::Json)]
pub async fn notebook_order(id: i32) -> Result<Vec<NotebookEntry>, ApiError> {
    let user = crate::api::auth::get_current_admin_user().await?;
    Ok(store::notebook_order(user.id, id).await?)
}
