//! 笔记的浏览器入口。认证适配后，统一调用 store 的版本与发布规则。
#![allow(clippy::unused_unit, deprecated)]
use crate::api::error::ApiError;
use crate::models::note::*;
use crate::models::public_note::PublicNote;
#[cfg(not(feature = "server"))]
use leptos::prelude::*;
#[cfg(feature = "server")]
pub mod attachments;
mod owner;
#[cfg(feature = "server")]
pub(crate) use owner::request;
pub use owner::*;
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

#[cfg(feature = "server")]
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
