//! 页面交互使用的 Axum JSON 接口。

use std::future::Future;

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::header::{CONTENT_TYPE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::post, RequestExt, Router};
use serde::{de::DeserializeOwned, Serialize};

use crate::api::auth::{self, AuthResponse};
use crate::api::error::{ApiError, FrameworkError};

// 传输参数在路由处定义，业务函数接收领域参数。
macro_rules! post_endpoint_route {
    ($router:expr, $endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => $handler:path $([ $headers:ident ])?) => {{
        #[derive(serde::Deserialize)]
        struct $args { $($field: $ty),* }
        $router.route(concat!("/api/", $endpoint), post(|request| {
            json_endpoint(concat!("/api/", $endpoint), request, |$args { $($field),* }, _headers| async move {
                $(let $headers = Some(&_headers);)?
                ($handler($($headers,)? $($field),*).await, HeaderMap::new())
            })
        }))
    }};
    ($router:expr, $endpoint:literal => $args:ty => $handler:path [ $headers:ident ]) => {{
        $router.route(concat!("/api/", $endpoint), post(|request| {
            json_endpoint(concat!("/api/", $endpoint), request, |args: $args, $headers| async move {
                ($handler(Some(&$headers), args).await, HeaderMap::new())
            })
        }))
    }};
    ($router:expr, $endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => owner |$owner:ident| $call:expr) => {{
        #[derive(serde::Deserialize)]
        struct $args { $($field: $ty),* }
        $router.route(concat!("/api/", $endpoint), post(|request| {
            json_endpoint(concat!("/api/", $endpoint), request, |$args { $($field),* }, headers| async move {
                let result = async {
                    let $owner = crate::api::auth::admin_user_request(Some(&headers)).await?.id;
                    Ok($call.await?)
                }
                .await;
                (result, HeaderMap::new())
            })
        }))
    }};
}

macro_rules! post_endpoints {
    (@step $router:expr,) => { $router };
    (@step $router:expr, $endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => owner |$owner:ident| $call:expr $(, $($rest:tt)*)?) => {{
        let router = post_endpoint_route!($router, $endpoint => $args { $($field: $ty),* } => owner |$owner| $call);
        post_endpoints!(@step router, $($($rest)*)?)
    }};
    (@step $router:expr, $endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => $handler:path $([ $headers:ident ])? $(, $($rest:tt)*)?) => {{
        let router = post_endpoint_route!($router, $endpoint => $args { $($field: $ty),* } => $handler $([ $headers ])?);
        post_endpoints!(@step router, $($($rest)*)?)
    }};
    (@step $router:expr, $endpoint:literal => $args:ty => $handler:path [ $headers:ident ] $(, $($rest:tt)*)?) => {{
        let router = post_endpoint_route!($router, $endpoint => $args => $handler [ $headers ]);
        post_endpoints!(@step router, $($($rest)*)?)
    }};
    ($($body:tt)*) => {{
        post_endpoints!(@step Router::new(), $($body)*)
    }};
}

mod admin;
mod feedback;

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    use crate::api::code_runner::{execute as runner, ExecRequest};
    use crate::api::{comments, posts};
    use crate::models::note::{NoteAction, NoteBatchTarget, NoteDraft, NotebookInput};
    use crate::notes::store;

    post_endpoints! {
        "suggest_posts" => SuggestPosts { query: String } => posts::suggest_posts_request [headers],
        "list_tags" => ListTags {} => posts::list_tags,
        "get_owned_note" => GetOwnedNote { id: i32, version: Option<i32> } => owner |owner| store::get(store::Access::Owner(owner), Some(id), None, version),
        "save_note" => SaveNote { draft: NoteDraft, before_notebooks: Option<Vec<i32>> } => owner |owner| store::save_with_notebooks(owner, draft, None, before_notebooks),
        "act_on_note" => ActOnNote { id: i32, expected_version: i32, action: NoteAction } => owner |owner| store::act(owner, id, expected_version, action, None),
        "batch_act_on_notes" => BatchActOnNotes { targets: Vec<NoteBatchTarget>, action: NoteAction } => owner |owner| store::batch_act(owner, targets, action),
        "note_history" => NoteHistory { id: i32 } => owner |owner| store::history(owner, id),
        "owned_notebooks" => OwnedNotebooks {} => owner |owner| store::notebooks(store::Access::Owner(owner)),
        "save_notebook" => SaveNotebook { input: NotebookInput } => owner |owner| store::save_notebook(owner, input),
        "notebook_candidates" => NotebookCandidatesList { id: i32, query: String, page: i32, only_missing: bool } => owner |owner| store::notebook_candidates(owner, id, query, page, only_missing),
        "add_notebook_notes" => AddNotebookNotes { id: i32, note_ids: Vec<i32> } => owner |owner| store::add_notebook_notes(owner, id, note_ids),
        "reorder_notebook" => ReorderNotebook { id: i32, note_ids: Vec<i32> } => owner |owner| store::reorder(owner, id, note_ids),
        "archive_notebook" => ArchiveNotebook { id: i32, archived: bool } => owner |owner| store::archive_notebook(owner, id, archived),
        "notebook_order" => NotebookOrder { id: i32 } => owner |owner| store::notebook_order(owner, id),
        "check_pending_status" => CheckPendingStatus { ids: Vec<i64> } => comments::check_pending_status_request [headers],
        "create_comment" => comments::CreateComment => comments::create_comment_request [headers],
        "start_exec" => StartExec { req: ExecRequest } => runner::start_exec_request [headers],
        "start_exec_stream" => StartExecStream { req: ExecRequest } => runner::start_exec_stream_request [headers],
        "get_exec_result" => GetExecResult { task_id: String } => runner::get_exec_result,
    }
    .merge(auth_routes())
    .merge(admin::routes())
    .merge(feedback::routes())
}

#[derive(serde::Deserialize)]
struct Register {
    username: String,
    email: String,
    password: String,
}

#[derive(serde::Deserialize)]
struct Login {
    username: String,
    password: String,
}

#[derive(serde::Deserialize)]
struct Logout {}

#[derive(serde::Deserialize)]
struct GetCurrentUser {}

fn auth_routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/api/register",
            post(|request| {
                json_endpoint(
                    "/api/register",
                    request,
                    |Register {
                         username,
                         email,
                         password,
                     },
                     headers| async move {
                        (
                            auth::register_request(Some(&headers), username, email, password).await,
                            HeaderMap::new(),
                        )
                    },
                )
            }),
        )
        .route(
            "/api/login",
            post(|request| {
                json_endpoint(
                    "/api/login",
                    request,
                    |Login { username, password }, headers| async move {
                        let mut cookie = None;
                        let result =
                            auth::login_request(Some(&headers), username, password, &mut cookie)
                                .await;
                        session_reply(result, cookie)
                    },
                )
            }),
        )
        .route(
            "/api/logout",
            post(|request| {
                json_endpoint("/api/logout", request, |Logout {}, headers| async move {
                    let mut cookie = None;
                    let result = auth::logout_request(Some(&headers), &mut cookie).await;
                    session_reply(result, cookie)
                })
            }),
        )
        .route(
            "/api/get_current_user",
            post(|request| {
                json_endpoint(
                    "/api/get_current_user",
                    request,
                    |GetCurrentUser {}, headers| async move {
                        (
                            auth::current_user_request(Some(&headers)).await,
                            HeaderMap::new(),
                        )
                    },
                )
            }),
        )
}

fn session_reply(
    result: Result<AuthResponse, ApiError>,
    cookie: Option<HeaderValue>,
) -> (Result<AuthResponse, ApiError>, HeaderMap) {
    let mut headers = HeaderMap::new();
    if let Some(cookie) = cookie {
        headers.append(SET_COOKIE, cookie);
    }
    (result, headers)
}

/// 在统一的包体上限下解码请求，并返回 JSON 与处理器提供的响应头。
async fn json_endpoint<Args, Output, Fut>(
    path: &'static str,
    request: Request,
    handler: impl FnOnce(Args, HeaderMap) -> Fut,
) -> Response
where
    Args: DeserializeOwned,
    Output: Serialize + Send,
    Fut: Future<Output = (Result<Output, ApiError>, HeaderMap)>,
{
    let (parts, body) = request.with_limited_body().into_parts();
    let feedback_key = feedback::key(path, &parts.headers);
    let args = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| error.to_string())
        .and_then(|body| serde_json::from_slice(&body).map_err(|error| error.to_string()));
    let (output, mut headers) = match args {
        Ok(args) => handler(args, parts.headers).await,
        Err(message) => (
            Err(ApiError::Framework(FrameworkError::Deserialization(
                message,
            ))),
            HeaderMap::new(),
        ),
    };
    let output = output.and_then(|output| {
        serde_json::to_vec(&output)
            .map_err(|error| ApiError::Framework(FrameworkError::Serialization(error.to_string())))
    });
    if let Some(key) = feedback_key {
        feedback::record(key, output.as_ref().err()).await;
    }
    let (status, body) = match output {
        Ok(body) => (StatusCode::OK, body),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::to_vec(&error).expect("API 错误只含可序列化的文本和类别"),
        ),
    };
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    (status, headers, body).into_response()
}
