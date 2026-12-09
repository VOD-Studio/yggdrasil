//! 笔记图片：原图随数据库备份；仅所有者或引用该图片的公开版本可读取。
use crate::db::pool::get_conn;
use axum::{
    extract::{Multipart, Path},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};

/// 保留修订附件同步的原有 Rust 导入路径。
pub use crate::notes::attachments::sync_refs;

/// 管理员会话的用户 id；未登录、会话失效与非 admin 一律视为无所有者。
async fn owner(headers: &HeaderMap) -> Option<i32> {
    crate::api::auth::require_admin_from_headers(headers)
        .await
        .ok()
        .map(|user| user.id)
}

pub async fn upload(headers: HeaderMap, mut multipart: Multipart) -> Response {
    let Some(owner_id) = owner(&headers).await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let ip = crate::api::rate_limit::get_client_ip(&headers).await;
    if crate::api::rate_limit::check_upload_limit(&ip).is_err() {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let data = match multipart.next_field().await {
        Ok(Some(field)) => match field.bytes().await {
            Ok(data) => data,
            _ => return StatusCode::BAD_REQUEST.into_response(),
        },
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    if data.len() > 5 * 1024 * 1024 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Some(mime) = crate::api::upload::detect_mime(&data) else {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    };
    let check = data.clone();
    let valid = tokio::task::spawn_blocking(move || {
        if crate::api::image::upload_dimensions(&check, mime).is_err() {
            return false;
        }
        if mime == "image/webp" {
            return crate::infra::webp::decode(&check).is_ok();
        }
        let Ok(mut reader) =
            image::ImageReader::new(std::io::Cursor::new(check)).with_guessed_format()
        else {
            return false;
        };
        reader.limits(crate::api::image::image_reader_limits());
        reader.decode().is_ok()
    })
    .await
    .unwrap_or(false);
    if !valid {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(client) = get_conn().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let id = uuid::Uuid::new_v4();
    if client
        .execute(
            "INSERT INTO note_attachments(id,owner_id,mime,data) VALUES ($1,$2,$3,$4)",
            &[&id, &owner_id, &mime, &&data[..]],
        )
        .await
        .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Json(serde_json::json!({"success":true,"url":format!("/note-media/{id}")})).into_response()
}

pub async fn read(headers: HeaderMap, Path(id): Path<String>) -> Response {
    let Ok(id) = uuid::Uuid::parse_str(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let owner_id = owner(&headers).await;
    let Ok(client) = get_conn().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let row = client.query_opt("SELECT mime,data FROM note_attachments a WHERE a.id=$1 AND
        (a.owner_id=$2 OR EXISTS (SELECT 1 FROM note_revision_attachments r JOIN notes n ON n.id=r.note_id
          WHERE r.attachment_id=a.id AND r.version=n.published_version AND n.deleted_at IS NULL))", &[&id,&owner_id]).await;
    let Ok(Some(row)) = row else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime: String = row.get(0);
    let data: Vec<u8> = row.get(1);
    // 每次重新鉴权，撤回发布后不残留可公开复用的浏览器/CDN缓存。
    (
        [
            ("content-type", mime.as_str()),
            ("cache-control", "private, no-store"),
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "same-origin"),
        ],
        data,
    )
        .into_response()
}
