//! 原生 Axum JSON 端点。迁移期间沿用现有浏览器的 POST 与响应协议。

use std::future::Future;

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::header::{ACCEPT, CONTENT_TYPE, LOCATION, REFERER, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::post, RequestExt, Router};
use base64::{engine::general_purpose::URL_SAFE, Engine};
use leptos::prelude::ServerFnError;
use reqwest::Url;
use serde::{de::DeserializeOwned, Serialize};

use crate::api::auth::{self, AuthResponse};
use crate::api::error::ApiError;

// 参数结构名也是旧 JSON 解码错误的一部分。这里保留请求形状，业务函数不持有传输状态。
macro_rules! post_endpoints {
    ($($endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => $handler:path $([ $headers:ident ])?),* $(,)?) => {{
        $(
            #[derive(serde::Deserialize)]
            struct $args { $($field: $ty),* }
        )*
        Router::new()
        $(
            .route(concat!("/api/", $endpoint), post(|request| {
                legacy_json(concat!("/api/", $endpoint), request, |$args { $($field),* }, _headers| async move {
                    $(let $headers = Some(&_headers);)?
                    ($handler($($headers,)? $($field),*).await, HeaderMap::new())
                })
            }))
        )*
    }};
}

mod admin;
mod feedback;

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    use crate::api::code_runner::{execute as runner, ExecRequest};
    use crate::api::notes::request as owner_notes;
    use crate::api::{changelog, comments, friends, notes, posts, settings, writing_guide};
    use crate::models::note::{NoteAction, NoteBatchTarget, NoteDraft, NoteFilter, NotebookInput};
    use crate::pages::components_showcase;

    post_endpoints! {
        "get_site_settings" => GetSiteSettings {} => settings::get_site_settings,
        "get_site_card" => GetSiteCard {} => settings::get_site_card,
        "list_friend_links" => ListFriendLinks {} => friends::list_friend_links,
        "list_archive_posts" => ListArchivePosts { page: i32 } => posts::list_archive_posts,
        "list_published_posts" => ListPublishedPosts { page: i32, per_page: i32 } => posts::list_published_posts,
        "get_posts_by_tag" => GetPostsByTag { tag_name: String } => posts::get_posts_by_tag,
        "get_post_by_slug" => GetPostBySlug { slug: String } => posts::get_post_by_slug,
        "get_public_post_by_slug" => GetPublicPostBySlug { slug: String } => posts::get_public_post_by_slug,
        "latest_post_outline" => LatestPostOutline {} => posts::latest_post_outline,
        "recommend_for_path" => RecommendForPath { path: String } => posts::recommend_for_path,
        "search_posts" => SearchPosts { query: String } => posts::search_posts_request [headers],
        "suggest_posts" => SuggestPosts { query: String } => posts::suggest_posts_request [headers],
        "posts_per_year" => PostsPerYear {} => posts::posts_per_year,
        "list_tags" => ListTags {} => posts::list_tags,
        "get_changelog" => GetChangelog {} => changelog::changelog_data,
        "latest_release" => LatestRelease {} => changelog::latest_release,
        "get_writing_guide" => GetWritingGuide {} => writing_guide::get_writing_guide,
        "get_showcase_data" => GetShowcaseData {} => components_showcase::get_showcase_data,
        "list_notes" => ListNotes { filter: NoteFilter } => notes::list_notes,
        "list_notebook_entries" => ListNotebookEntries { id: i32, page: i32 } => notes::list_notebook_entries,
        "recent_public_notes" => RecentPublicNotes {} => notes::recent_public_notes,
        "get_note" => GetNote { slug: String } => notes::get_note,
        "note_stats" => NoteStatsSummary {} => notes::note_stats,
        "get_note_context" => GetNoteContext { slug: String, book: Option<i32> } => notes::get_note_context,
        "list_notebooks" => ListNotebooks {} => notes::list_notebooks,
        "list_owned_notes" => ListOwnedNotes { filter: NoteFilter } => owner_notes::list_owned_notes [headers],
        "get_owned_note" => GetOwnedNote { id: i32, version: Option<i32> } => owner_notes::get_owned_note [headers],
        "save_note" => SaveNote { draft: NoteDraft, before_notebooks: Option<Vec<i32>> } => owner_notes::save_note [headers],
        "act_on_note" => ActOnNote { id: i32, expected_version: i32, action: NoteAction } => owner_notes::act_on_note [headers],
        "batch_act_on_notes" => BatchActOnNotes { targets: Vec<NoteBatchTarget>, action: NoteAction } => owner_notes::batch_act_on_notes [headers],
        "note_history" => NoteHistory { id: i32 } => owner_notes::note_history [headers],
        "owned_notebooks" => OwnedNotebooks {} => owner_notes::owned_notebooks [headers],
        "save_notebook" => SaveNotebook { input: NotebookInput } => owner_notes::save_notebook [headers],
        "notebook_candidates" => NotebookCandidatesList { id: i32, query: String, page: i32, only_missing: bool } => owner_notes::notebook_candidates [headers],
        "add_notebook_notes" => AddNotebookNotes { id: i32, note_ids: Vec<i32> } => owner_notes::add_notebook_notes [headers],
        "reorder_notebook" => ReorderNotebook { id: i32, note_ids: Vec<i32> } => owner_notes::reorder_notebook [headers],
        "archive_notebook" => ArchiveNotebook { id: i32, archived: bool } => owner_notes::archive_notebook [headers],
        "notebook_order" => NotebookOrder { id: i32 } => owner_notes::notebook_order [headers],
        "get_comments" => GetComments { post_id: i32 } => comments::get_comments,
        "check_pending_status" => CheckPendingStatus { ids: Vec<i64> } => comments::check_pending_status_request [headers],
        "start_exec" => StartExec { req: ExecRequest } => runner::start_exec_request [headers],
        "start_exec_stream" => StartExecStream { req: ExecRequest } => runner::start_exec_stream_request [headers],
        "get_exec_result" => GetExecResult { task_id: String } => runner::get_exec_result,
    }
    .route("/api/create_comment", post(|request| {
        legacy_json("/api/create_comment", request, |args: comments::CreateComment, headers| async move {
            (comments::create_comment_request(Some(&headers), args).await, HeaderMap::new())
        })
    }))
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
                legacy_json(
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
                legacy_json(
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
                legacy_json("/api/logout", request, |Logout {}, headers| async move {
                    let mut cookie = None;
                    let result = auth::logout_request(Some(&headers), &mut cookie).await;
                    session_reply(result, cookie)
                })
            }),
        )
        .route(
            "/api/get_current_user",
            post(|request| {
                legacy_json(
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

/// 浏览器保持原 JSON 协议和表单回跳，处理器直接运行在 Axum 中。
async fn legacy_json<Args, Output, Fut>(
    path: &'static str,
    request: Request,
    handler: impl FnOnce(Args, HeaderMap) -> Fut,
) -> Response
where
    Args: DeserializeOwned,
    Output: Serialize + Send,
    Fut: Future<Output = (Result<Output, ApiError>, HeaderMap)>,
{
    // 先应用和旧端点相同的 Axum 包体上限，再移交原请求头。
    let (parts, body) = request.with_limited_body().into_parts();
    let feedback_key = feedback::key(path, &parts.headers);
    let form_target = parts
        .headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .filter(|accept| accept.contains("text/html"))
        .map(|_| {
            parts
                .headers
                .get(REFERER)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("/")
                .to_owned()
        });
    let args = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| error.to_string())
        .and_then(|body| serde_json::from_slice(&body).map_err(|error| error.to_string()));
    let (output, mut headers) = match args {
        Ok(args) => handler(args, parts.headers).await,
        Err(message) => (
            Err(ApiError::Framework(ServerFnError::Deserialization(message))),
            HeaderMap::new(),
        ),
    };
    let output = output.and_then(|output| {
        serde_json::to_vec(&output)
            .map_err(|error| ApiError::Framework(ServerFnError::Serialization(error.to_string())))
    });
    if let Some(key) = feedback_key {
        feedback::record(key, output.as_ref().err()).await;
    }
    let (mut status, body, redirect) = match output {
        Ok(body) => (StatusCode::OK, body, form_target.map(clear_form_error)),
        Err(error) => {
            let body = serde_json::to_vec(&error).expect("API 错误只含可序列化的文本和类别");
            let redirect = form_target.map(|target| add_form_error(target, path, &body));
            headers.insert("serverfnerror", HeaderValue::from_static(path));
            (StatusCode::INTERNAL_SERVER_ERROR, body, redirect)
        }
    };
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(target) = redirect.and_then(|target| HeaderValue::from_str(&target).ok()) {
        headers.insert(LOCATION, target);
        status = StatusCode::FOUND;
    }
    (status, headers, body).into_response()
}

fn clear_form_error(target: String) -> String {
    let Ok(mut url) = Url::parse(&target) else {
        return target;
    };
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(name, _)| name != "__path" && name != "__err")
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut().clear().extend_pairs(pairs);
    url.into()
}

fn add_form_error(target: String, path: &str, body: &[u8]) -> String {
    let Ok(mut url) = Url::parse(&target) else {
        return target;
    };
    url.query_pairs_mut()
        .append_pair("__path", path)
        .append_pair("__err", &URL_SAFE.encode(body));
    url.into()
}
