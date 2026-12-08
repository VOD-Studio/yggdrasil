//! 站长侧的笔记与笔记本接口，校验身份后调用领域服务。

use crate::api::error::ApiError;
use crate::models::note::*;

use crate::api::auth::admin_user_request;
use crate::api::notes::store;

macro_rules! owner_endpoints {
    ($( $name:ident($($arg:ident: $ty:ty),*) -> $result:ty => |$id:ident| $call:expr; )*) => {
        $(
            pub(crate) async fn $name(headers: Option<&http::HeaderMap>, $($arg: $ty),*) -> Result<$result, ApiError> {
                let $id = admin_user_request(headers).await?.id;
                Ok($call.await?)
            }
        )*
    };
}

owner_endpoints! {
    list_owned_notes(filter: NoteFilter) -> NotePage
        => |owner| store::list(store::Access::Owner(owner), filter);
    get_owned_note(id: i32, version: Option<i32>) -> Note
        => |owner| store::get(store::Access::Owner(owner), Some(id), None, version);
    save_note(draft: NoteDraft, before_notebooks: Option<Vec<i32>>) -> Note
        => |owner| store::save_with_notebooks(owner, draft, None, before_notebooks);
    act_on_note(id: i32, expected_version: i32, action: NoteAction) -> Note
        => |owner| store::act(owner, id, expected_version, action, None);
    batch_act_on_notes(targets: Vec<NoteBatchTarget>, action: NoteAction) -> ()
        => |owner| store::batch_act(owner, targets, action);
    note_history(id: i32) -> Vec<NoteRevision>
        => |owner| store::history(owner, id);
    owned_notebooks() -> Vec<Notebook>
        => |owner| store::notebooks(store::Access::Owner(owner));
    save_notebook(input: NotebookInput) -> ()
        => |owner| store::save_notebook(owner, input);
    notebook_candidates(id: i32, query: String, page: i32, only_missing: bool) -> NotebookCandidates
        => |owner| store::notebook_candidates(owner, id, query, page, only_missing);
    add_notebook_notes(id: i32, note_ids: Vec<i32>) -> NotebookAddResult
        => |owner| store::add_notebook_notes(owner, id, note_ids);
    reorder_notebook(id: i32, note_ids: Vec<i32>) -> ()
        => |owner| store::reorder(owner, id, note_ids);
    archive_notebook(id: i32, archived: bool) -> ()
        => |owner| store::archive_notebook(owner, id, archived);
    notebook_order(id: i32) -> Vec<NotebookEntry>
        => |owner| store::notebook_order(owner, id);
}
