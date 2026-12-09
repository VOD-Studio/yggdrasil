//! 友链提交完成后，允许同一会话在换页后的文档中读取一次反馈。

use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::Path;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Json, Router};
use moka::future::Cache;
use serde::Serialize;
use uuid::Uuid;

use crate::api::error::ApiError;
use crate::auth::session::{hash_token, session_from_headers};

type FeedbackKey = (String, Uuid);

#[derive(Clone, Serialize)]
struct Feedback {
    ok: bool,
    reason: String,
}

static FEEDBACK: LazyLock<Cache<FeedbackKey, Feedback>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(2048)
        .time_to_live(Duration::from_secs(120))
        .build()
});

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().route("/api/friend-write-status/{receipt}", get(status))
}

pub(super) fn key(path: &str, headers: &HeaderMap) -> Option<FeedbackKey> {
    if !matches!(
        path,
        "/api/create_friend_link" | "/api/update_friend_link" | "/api/delete_friend_link"
    ) {
        return None;
    }
    let id = headers.get("x-ygg-receipt")?.to_str().ok()?.parse().ok()?;
    let session = session_from_headers(headers)?;
    Some((hash_token(session), id))
}

pub(super) async fn record(key: FeedbackKey, error: Option<&ApiError>) {
    FEEDBACK
        .insert(
            key,
            Feedback {
                ok: error.is_none(),
                reason: error
                    .and_then(crate::utils::error::error_reason)
                    .unwrap_or_default(),
            },
        )
        .await;
}

async fn status(Path(receipt): Path<String>, headers: HeaderMap) -> Response {
    let Ok(receipt) = receipt.parse() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let write = if crate::api::auth::admin_user_request(Some(&headers))
        .await
        .is_ok()
    {
        let key = (
            hash_token(session_from_headers(&headers).unwrap_or_default()),
            receipt,
        );
        FEEDBACK.get(&key).await
    } else {
        return (
            [(header::CACHE_CONTROL, "no-store")],
            StatusCode::UNAUTHORIZED,
        )
            .into_response();
    };
    let reply = match write {
        Some(result) => Json(result).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], reply).into_response()
}
