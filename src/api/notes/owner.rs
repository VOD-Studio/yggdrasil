//! 站长侧的笔记与笔记本接口。旧浏览器调用与 Axum 复用认证和领域操作。

use crate::api::error::ApiError;
use crate::models::note::*;
#[cfg(not(feature = "server"))]
use leptos::prelude::*;

macro_rules! owner_endpoints {
    ($( $rpc:ident, $path:literal, $name:ident($($arg:ident: $ty:ty),*) -> $result:ty => |$id:ident| $call:expr; )*) => {
        $(
            #[cfg_attr(not(feature = "server"), server($rpc, endpoint = $path, input = leptos::server_fn::codec::Json))]
            pub async fn $name($($arg: $ty),*) -> Result<$result, ApiError> {
                let headers = crate::request_ctx::request_headers();
                request::$name(headers.as_ref(), $($arg),*).await
            }
        )*

        #[cfg(feature = "server")]
        pub(crate) mod request {
            use super::*;
            use crate::api::auth::admin_user_request;
            use crate::api::notes::store;

            $(
                pub(crate) async fn $name(headers: Option<&http::HeaderMap>, $($arg: $ty),*) -> Result<$result, ApiError> {
                    let $id = admin_user_request(headers).await?.id;
                    Ok($call.await?)
                }
            )*
        }
    };
}

owner_endpoints! {
    ListOwnedNotes, "list_owned_notes", list_owned_notes(filter: NoteFilter) -> NotePage
        => |owner| store::list(store::Access::Owner(owner), filter);
    GetOwnedNote, "get_owned_note", get_owned_note(id: i32, version: Option<i32>) -> Note
        => |owner| store::get(store::Access::Owner(owner), Some(id), None, version);
    SaveNote, "save_note", save_note(draft: NoteDraft, before_notebooks: Option<Vec<i32>>) -> Note
        => |owner| store::save_with_notebooks(owner, draft, None, before_notebooks);
    ActOnNote, "act_on_note", act_on_note(id: i32, expected_version: i32, action: NoteAction) -> Note
        => |owner| store::act(owner, id, expected_version, action, None);
    BatchActOnNotes, "batch_act_on_notes", batch_act_on_notes(targets: Vec<NoteBatchTarget>, action: NoteAction) -> ()
        => |owner| store::batch_act(owner, targets, action);
    NoteHistory, "note_history", note_history(id: i32) -> Vec<NoteRevision>
        => |owner| store::history(owner, id);
    OwnedNotebooks, "owned_notebooks", owned_notebooks() -> Vec<Notebook>
        => |owner| store::notebooks(store::Access::Owner(owner));
    SaveNotebook, "save_notebook", save_notebook(input: NotebookInput) -> ()
        => |owner| store::save_notebook(owner, input);
    NotebookCandidatesList, "notebook_candidates", notebook_candidates(id: i32, query: String, page: i32, only_missing: bool) -> NotebookCandidates
        => |owner| store::notebook_candidates(owner, id, query, page, only_missing);
    AddNotebookNotes, "add_notebook_notes", add_notebook_notes(id: i32, note_ids: Vec<i32>) -> NotebookAddResult
        => |owner| store::add_notebook_notes(owner, id, note_ids);
    ReorderNotebook, "reorder_notebook", reorder_notebook(id: i32, note_ids: Vec<i32>) -> ()
        => |owner| store::reorder(owner, id, note_ids);
    ArchiveNotebook, "archive_notebook", archive_notebook(id: i32, archived: bool) -> ()
        => |owner| store::archive_notebook(owner, id, archived);
    NotebookOrder, "notebook_order", notebook_order(id: i32) -> Vec<NotebookEntry>
        => |owner| store::notebook_order(owner, id);
}
