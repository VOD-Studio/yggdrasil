//! 笔记图片：原图随数据库备份；仅所有者或引用该图片的公开版本可读取。
use crate::api::upload::{
    check_content_length, detect_mime, read_field_limited, too_large_error, upload_error,
};
use crate::db::pool::get_conn;
use axum::{
    extract::{ConnectInfo, Extension, Multipart, Path},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use std::net::SocketAddr;

/// 管理员会话的用户 id；未登录、会话失效与非 admin 一律视为无所有者。
async fn owner(headers: &HeaderMap) -> Option<i32> {
    crate::api::auth::require_admin_from_headers(headers)
        .await
        .ok()
        .map(|user| user.id)
}

#[derive(Debug)]
enum NoteImageError {
    Empty,
    TooLarge(usize),
    BadType,
    Oversized,
    Corrupt,
}

impl NoteImageError {
    fn into_response(self) -> Response {
        match self {
            NoteImageError::TooLarge(max_bytes) => too_large_error(max_bytes).into_response(),
            NoteImageError::Empty => {
                upload_error(StatusCode::BAD_REQUEST, "空文件").into_response()
            }
            NoteImageError::BadType => {
                upload_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "不支持的文件类型").into_response()
            }
            NoteImageError::Oversized => {
                upload_error(StatusCode::BAD_REQUEST, "图片尺寸超过上限").into_response()
            }
            NoteImageError::Corrupt => {
                upload_error(StatusCode::BAD_REQUEST, "图片文件损坏或格式不正确").into_response()
            }
        }
    }
}

async fn validate_note_image(
    data: bytes::Bytes,
    max_bytes: usize,
) -> Result<&'static str, NoteImageError> {
    if data.is_empty() {
        return Err(NoteImageError::Empty);
    }
    if data.len() > max_bytes {
        return Err(NoteImageError::TooLarge(max_bytes));
    }
    let Some(mime) = detect_mime(&data) else {
        return Err(NoteImageError::BadType);
    };
    tokio::task::spawn_blocking(move || validate_note_image_blocking(&data, mime))
        .await
        .unwrap_or(Err(NoteImageError::Corrupt))?;
    Ok(mime)
}

fn validate_note_image_blocking(data: &[u8], mime: &'static str) -> Result<(), NoteImageError> {
    if let Err(msg) = crate::api::image::upload_dimensions(data, mime) {
        tracing::warn!("note upload dimensions check failed: {msg}");
        return Err(if msg.contains("损坏") {
            NoteImageError::Corrupt
        } else {
            NoteImageError::Oversized
        });
    }
    if mime == "image/webp" {
        return crate::infra::webp::decode(data)
            .map(|_| ())
            .map_err(|_| NoteImageError::Corrupt);
    }
    let format = match mime {
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/png" => image::ImageFormat::Png,
        "image/gif" => image::ImageFormat::Gif,
        _ => return Err(NoteImageError::BadType),
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    reader.limits(crate::api::image::image_reader_limits());
    match reader.decode() {
        Ok(_) => Ok(()),
        Err(image::ImageError::Limits(e)) => {
            tracing::warn!("note upload exceeded decoder limits: {e}");
            Err(NoteImageError::Oversized)
        }
        Err(e) => {
            tracing::warn!("note upload decode failed: {e}");
            Err(NoteImageError::Corrupt)
        }
    }
}

pub async fn upload(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let Some(owner_id) = owner(&headers).await else {
        return upload_error(StatusCode::UNAUTHORIZED, "未登录或登录已过期").into_response();
    };
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr);
    let ip = crate::api::rate_limit::get_client_ip_with_peer(&headers, peer).await;
    if let Err(msg) = crate::api::rate_limit::check_upload_limit(&ip) {
        return upload_error(StatusCode::TOO_MANY_REQUESTS, msg).into_response();
    }
    let max_bytes = crate::api::settings::runtime_upload_settings()
        .await
        .note_max_file_size_bytes();
    if let Err(err) = check_content_length(&headers, max_bytes) {
        return err.into_response();
    }
    let mut field = match multipart.next_field().await {
        Ok(Some(field)) => field,
        Ok(None) => return upload_error(StatusCode::BAD_REQUEST, "未找到文件").into_response(),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return too_large_error(max_bytes).into_response();
        }
        Err(e) => {
            tracing::error!("NoteUpload multipart error: {e:?}");
            return upload_error(StatusCode::BAD_REQUEST, "文件读取失败").into_response();
        }
    };
    let data = match read_field_limited(&mut field, max_bytes, "NoteUpload").await {
        Ok(data) => data,
        Err(err) => return err.into_response(),
    };
    let mime = match validate_note_image(data.clone(), max_bytes).await {
        Ok(mime) => mime,
        Err(err) => return err.into_response(),
    };
    let Ok(client) = get_conn().await else {
        return upload_error(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用").into_response();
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
        return upload_error(StatusCode::INTERNAL_SERVER_ERROR, "文件保存失败").into_response();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::DynamicImage::new_rgba8(width, height);
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn validate_note_image_distinguishes_size_dimension_and_corruption() {
        let png = bytes::Bytes::from(encode_png(2, 2));
        assert_eq!(
            validate_note_image(png.clone(), png.len()).await.unwrap(),
            "image/png"
        );
        assert!(matches!(
            validate_note_image(png.clone(), png.len() - 1).await,
            Err(NoteImageError::TooLarge(_))
        ));
        assert!(matches!(
            validate_note_image(bytes::Bytes::new(), 1024).await,
            Err(NoteImageError::Empty)
        ));
        assert!(matches!(
            validate_note_image(bytes::Bytes::from_static(b"plain text"), 1024).await,
            Err(NoteImageError::BadType)
        ));
        let oversized = bytes::Bytes::from(encode_png(*crate::config::MAX_IMAGE_DIMENSION + 1, 1));
        assert!(matches!(
            validate_note_image(oversized, 1024 * 1024).await,
            Err(NoteImageError::Oversized)
        ));
        let corrupt = bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\nnot-valid");
        assert!(matches!(
            validate_note_image(corrupt, 1024).await,
            Err(NoteImageError::Corrupt)
        ));
    }
}
