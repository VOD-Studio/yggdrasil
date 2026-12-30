//! 图片上传：web / 评论 / MCP 三入口共用 `process_image_upload` 入库流水线。
//!
//! 流水线：magic bytes 检 MIME → 大小/尺寸校验 → SHA-256 精确去重（CAS，复用已有行与文件，
//! 并发由唯一索引 + ON CONFLICT 兜底）→ GIF/WebP 解码校验 → `spawn_blocking` 转码
//! （JPEG/PNG 仅在 WebP 更小时转）→ 按日期落盘 `uploads/` → assets 登记。

use axum::extract::{ConnectInfo, Extension, Multipart};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::net::SocketAddr;

const ALLOWED_MIME_TYPES: &[&str] = &["image/jpeg", "image/png", "image/gif", "image/webp"];
use crate::utils::server::MAX_FILE_SIZE;

/// Multipart 边界与表单头预留宽限（1 MiB），用于请求体上限与 Content-Length 预检。
pub(crate) const IMAGE_MULTIPART_SLACK: usize = 1024 * 1024;

type UploadResponse = Result<Json<Value>, (StatusCode, Json<Value>)>;

/// 构造统一的 JSON 错误响应：`{ "success": false, "error": msg }`（备份导入与笔记上传复用）。
pub(crate) fn upload_error<T: serde::Serialize>(
    status: StatusCode,
    msg: T,
) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "success": false, "error": msg })))
}

/// 构造统一的 413 体积超限错误响应（附带当前上限便于排障）。
pub(crate) fn too_large_error(max_bytes: usize) -> (StatusCode, Json<Value>) {
    let message = if max_bytes >= 1024 * 1024 && max_bytes.is_multiple_of(1024 * 1024) {
        format!("文件超过大小限制（上限 {}MB）", max_bytes / (1024 * 1024))
    } else {
        format!("文件超过大小限制（上限 {max_bytes} 字节）")
    };
    upload_error(StatusCode::PAYLOAD_TOO_LARGE, message)
}

/// 按 Content-Length 提前拒绝明显超过上限的上传请求，避免无效缓冲。
pub(crate) fn check_content_length(
    headers: &HeaderMap,
    max_bytes: usize,
) -> Result<(), (StatusCode, Json<Value>)> {
    let limit = max_bytes.saturating_add(IMAGE_MULTIPART_SLACK);
    if let Some(len) = headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
    {
        if len > limit {
            return Err(too_large_error(max_bytes));
        }
    }
    Ok(())
}

/// 流式读取 multipart 单文件字段，超出 `max_bytes` 立即中止并返回 413。
pub(crate) async fn read_field_limited(
    field: &mut axum::extract::multipart::Field<'_>,
    max_bytes: usize,
    log_ctx: &str,
) -> Result<bytes::Bytes, (StatusCode, Json<Value>)> {
    let mut buf = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            return too_large_error(max_bytes);
        }
        tracing::error!("{log_ctx} read file error: {:?}", e);
        upload_error(StatusCode::BAD_REQUEST, "文件读取失败")
    })? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(too_large_error(max_bytes));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(bytes::Bytes::from(buf))
}

async fn client_ip(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> String {
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr);
    crate::api::rate_limit::get_client_ip_with_peer(headers, peer).await
}

/// Web 端单文件 multipart 读取与入库（admin 与评论上传共用）。
async fn handle_web_upload(
    headers: &HeaderMap,
    mut multipart: Multipart,
    max_bytes: usize,
    log_ctx: &str,
) -> UploadResponse {
    check_content_length(headers, max_bytes)?;

    let mut field = match multipart.next_field().await {
        Ok(Some(f)) => f,
        Ok(None) => return Err(upload_error(StatusCode::BAD_REQUEST, "未找到文件")),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return Err(too_large_error(max_bytes));
        }
        Err(e) => {
            tracing::error!("{log_ctx} multipart error: {:?}", e);
            return Err(upload_error(StatusCode::BAD_REQUEST, "文件读取失败"));
        }
    };

    // 早拒非法声明类型（快速路径，避免读字节后再判）；流水线仍以 magic bytes 为权威。
    if !ALLOWED_MIME_TYPES.contains(&field.content_type().unwrap_or("")) {
        return Err(upload_error(StatusCode::BAD_REQUEST, "不支持的文件类型"));
    }

    // 原始文件名（客户端提供，仅作 assets 表展示字段）；需在流式读取前取出。
    let original_filename = field.file_name().map(str::to_string);
    let data = read_field_limited(&mut field, max_bytes, log_ctx).await?;

    let out = process_image_upload(data, original_filename, None, max_bytes)
        .await
        .map_err(UploadError::into_http_error)?;
    Ok(Json(json!({
        "success": true,
        "url": out.url,
        "reused": out.reused
    })))
}

/// Web 端图片上传 handler（cookie 鉴权 admin）；`ConnectInfo` 可选以兼容单测。
pub async fn upload_image(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    multipart: Multipart,
) -> UploadResponse {
    let ip = client_ip(connect_info, &headers).await;
    if let Err(msg) = crate::api::rate_limit::check_upload_limit(&ip) {
        return Err(upload_error(StatusCode::TOO_MANY_REQUESTS, msg));
    }

    crate::api::auth::require_admin_from_headers(&headers)
        .await
        .map_err(|(status, msg)| upload_error(status, msg))?;

    let max_bytes = crate::api::settings::runtime_upload_settings()
        .await
        .max_file_size_bytes();
    handle_web_upload(&headers, multipart, max_bytes, "Upload").await
}

/// 评论图片上传 handler（允许匿名，使用独立双层限流桶与 admin 隔离；孤儿图由后台任务回收）。
/// 匿名上传上限不超过默认的 5 MiB（避免站长放宽文章上限后放大匿名磁盘风险）。
pub async fn comment_upload_image(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    multipart: Multipart,
) -> UploadResponse {
    let ip = client_ip(connect_info, &headers).await;
    if let Err(msg) = crate::api::rate_limit::check_comment_upload_limit(&ip) {
        return Err(upload_error(StatusCode::TOO_MANY_REQUESTS, msg));
    }

    let max_bytes = crate::api::settings::runtime_upload_settings()
        .await
        .max_file_size_bytes()
        .min(MAX_FILE_SIZE);
    handle_web_upload(&headers, multipart, max_bytes, "Comment").await
}

/// MCP 端图片上传 handler（bearer 鉴权 + 独立限流，不经 JSON-RPC 以绕开 4MiB 限制）。
pub async fn mcp_upload_image(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> UploadResponse {
    // 0. 解析 bearer 要查库：先按 IP 限流，伪造令牌洪泛在此拦下。
    let ip = client_ip(connect_info, &headers).await;
    if let Err(msg) = crate::api::rate_limit::check_mcp_preauth_limit(&ip) {
        return Err(upload_error(StatusCode::TOO_MANY_REQUESTS, msg));
    }

    // 1. bearer → principal（含 scope 校验：media 需要 write）。
    let principal = crate::mcp::auth::resolve_bearer_principal(&headers)
        .await
        .map_err(|status| upload_error(status, "未授权或令牌无效"))?;
    if !principal
        .scope
        .grants(crate::models::mcp_token::TokenScope::Write)
    {
        return Err(upload_error(
            StatusCode::FORBIDDEN,
            "权限不足：需要 write 作用域",
        ));
    }

    // 2. token-keyed 限流（与 /mcp 中间件的 MCP_LIMITER 隔离：上传单独配额）。
    if let Err(msg) = crate::mcp::auth::check_mcp_upload_limit(&principal.token_id) {
        return Err(upload_error(StatusCode::TOO_MANY_REQUESTS, msg));
    }

    let max_bytes = crate::api::settings::runtime_upload_settings()
        .await
        .max_file_size_bytes();
    check_content_length(&headers, max_bytes)?;

    // 3. 支持 file + 可选 alt，字段顺序不限；不接受重复字段。
    let mut file = None;
    let mut alt = None;
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                return Err(too_large_error(max_bytes));
            }
            Err(_) => return Err(upload_error(StatusCode::BAD_REQUEST, "文件读取失败")),
        };
        if field.name() == Some("alt") {
            if alt.is_some() {
                return Err(upload_error(StatusCode::BAD_REQUEST, "alt 字段重复"));
            }
            alt = match field.text().await {
                Ok(value) => Some(value),
                Err(_) => return Err(upload_error(StatusCode::BAD_REQUEST, "alt 读取失败")),
            };
        } else if field.name() == Some("file") || field.file_name().is_some() {
            if file.is_some() {
                return Err(upload_error(
                    StatusCode::BAD_REQUEST,
                    "每次只允许上传一个文件",
                ));
            }
            if !ALLOWED_MIME_TYPES.contains(&field.content_type().unwrap_or("")) {
                return Err(upload_error(StatusCode::BAD_REQUEST, "不支持的文件类型"));
            }
            let filename = field.file_name().map(str::to_string);
            let data = read_field_limited(&mut field, max_bytes, "MCP").await?;
            file = Some((data, filename));
        } else {
            return Err(upload_error(StatusCode::BAD_REQUEST, "未知的上传字段"));
        }
    }
    let Some((data, original_filename)) = file else {
        return Err(upload_error(StatusCode::BAD_REQUEST, "未找到文件"));
    };

    // 4. 共享入库流水线。
    let out = process_image_upload(data, original_filename, alt, max_bytes)
        .await
        .map_err(UploadError::into_http_error)?;
    Ok(Json(json!({
        "success": true,
        "url": out.url,
        "asset_id": out.asset_id,
        "alt": out.alt,
        "reused": out.reused,
        "width": out.width,
        "height": out.height,
        "mime": out.mime
    })))
}

/// 单条图片入库的结果。
#[derive(Debug, serde::Serialize)]
pub(crate) struct UploadOutcome {
    /// 可直接嵌入 Markdown 的相对 URL：`/uploads/YYYY/MM/DD/HHMMSS.uuid.ext`。
    pub url: String,
    /// 素材注册表 ID，重复上传返回同一 ID。
    pub asset_id: String,
    pub alt: Option<String>,
    /// 是否命中已登记素材（内容去重或并发竞态复用）。
    pub reused: bool,
    pub width: u32,
    pub height: u32,
    /// 最终 MIME（转码后；JPEG→WebP 成功则为 image/webp）。
    pub mime: String,
}

/// 流水线错误：映射到 HTTP 状态 + 脱敏消息（不泄露 SQL/路径细节）。
#[derive(Debug)]
pub(crate) enum UploadError {
    Empty,
    BadType,         // magic bytes 无法识别为 JPEG/PNG/GIF/WebP
    TooLarge(usize), // 超过当前配置的字节上限
    Oversized,       // 像素或解码内存超过上限
    Corrupt,         // 解码失败
    /// 内部错误详情已记录在日志中。
    Internal,
}

impl UploadError {
    /// 在服务端记录内部错误的上下文与详情。
    fn internal<E: std::fmt::Display>(e: E, ctx: &'static str) -> Self {
        tracing::error!("upload {ctx}: {e}");
        UploadError::Internal
    }

    /// 将错误映射为 HTTP 状态和脱敏的 JSON 响应。
    fn into_http_error(self) -> (StatusCode, Json<Value>) {
        match self {
            UploadError::TooLarge(max_bytes) => too_large_error(max_bytes),
            UploadError::Empty => upload_error(StatusCode::BAD_REQUEST, "空文件"),
            UploadError::BadType => upload_error(StatusCode::BAD_REQUEST, "不支持的文件类型"),
            UploadError::Oversized => upload_error(StatusCode::BAD_REQUEST, "图片尺寸超过上限"),
            UploadError::Corrupt => {
                upload_error(StatusCode::BAD_REQUEST, "图片文件损坏或格式不正确")
            }
            UploadError::Internal => {
                upload_error(StatusCode::INTERNAL_SERVER_ERROR, "文件保存失败")
            }
        }
    }
}

/// 单一图片入库流水线（以 magic bytes 为唯一 MIME 真相，含 CAS 去重与并发竞态补偿）。
pub(crate) async fn process_image_upload(
    data: bytes::Bytes,
    original_filename: Option<String>,
    alt: Option<String>,
    max_bytes: usize,
) -> Result<UploadOutcome, UploadError> {
    if data.is_empty() {
        return Err(UploadError::Empty);
    }
    if data.len() > max_bytes {
        return Err(UploadError::TooLarge(max_bytes));
    }

    // 1. magic bytes 检 MIME（不信任声明类型/扩展名）。
    let mime_type = detect_mime(&data).ok_or(UploadError::BadType)?;

    // 2. 仅读 header 校验尺寸/像素上限，并拿回 (w,h) 供 assets 登记，避免二次解析。
    //    超限与损坏区分返回，避免把损坏头误报为超限。
    let (img_width, img_height) =
        crate::api::image::upload_dimensions(&data, mime_type).map_err(|msg| {
            tracing::warn!("upload dimensions check failed: {msg}");
            if msg.contains("损坏") {
                UploadError::Corrupt
            } else {
                UploadError::Oversized
            }
        })?;

    let alt = alt.map(|value| value.trim().to_string());
    let is_gif = mime_type == "image/gif";
    let is_webp = mime_type == "image/webp";

    // 3. CAS 去重：按原始字节 SHA-256 命中则刷新时间戳重启清理保护窗并复用；
    //    若磁盘文件已丢失（幽灵记录）则继续走完整流程把文件补回原路径。
    let content_hash = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(&data))
    };
    let missing_path = {
        let client = crate::db::pool::get_conn()
            .await
            .map_err(|e| UploadError::internal(e, "dedup conn"))?;
        let reused = client
            .query_opt(
                "UPDATE assets SET created_at = NOW(), updated_at = NOW(), \
                 alt = CASE WHEN $2::text IS NULL THEN alt ELSE NULLIF($2, '') END \
                 WHERE content_hash = $1 RETURNING id, path, mime, width, height, alt",
                &[&content_hash, &alt],
            )
            .await
            .map_err(|e| UploadError::internal(e, "dedup check"))?;
        match reused {
            Some(row) => {
                let path: String = row.get("path");
                // 只有确认不存在才补写；stat 出错（如权限）按存在处理，维持原复用行为。
                if matches!(
                    tokio::fs::try_exists(format!("uploads/{path}")).await,
                    Ok(false)
                ) {
                    tracing::warn!(
                        "Asset file missing, restoring from upload: {} (hash {})",
                        path,
                        &content_hash[..12]
                    );
                    Some(path)
                } else {
                    tracing::info!(
                        "Image deduped: reuse {} (hash {})",
                        path,
                        &content_hash[..12]
                    );
                    return Ok(upload_outcome(&row, true));
                }
            }
            None => None,
        }
    };

    // 4. GIF/WebP 解码校验（不经过重编码的格式必须验真，防伪造扩展名的恶意文件）。
    //    GIF 走 image::load_from_memory 会完整解码，移到阻塞线程池避免拖住 async 运行时。
    if is_gif || is_webp {
        let validate_data = data.clone();
        let validate_mime = mime_type.to_string();
        let is_valid = tokio::task::spawn_blocking(move || {
            validate_raw_image(&validate_data, validate_mime.as_str())
        })
        .await
        .map_err(|e| UploadError::internal(e, "validate task"))?;
        if !is_valid {
            return Err(UploadError::Corrupt);
        }
    }

    // 5. 转码与解码验真：GIF/WebP 原样；JPEG/PNG 必须完整解码通过，仅在 WebP 更小时转。
    //    Bytes clone 廉价（引用计数 +1），move 进阻塞闭包无需全文件深拷贝。
    let (final_data, final_ext) = transcode(data, mime_type, is_gif, is_webp).await?;

    // 6. 落盘路径：补写幽灵记录且扩展名不变时沿用原路径，文章里已有的 URL 随之恢复；
    //    否则按上传时间组织目录：uploads/YYYY/MM/DD。
    let final_mime = mime_for_ext(&final_ext);
    let restore_in_place = missing_path
        .as_deref()
        .filter(|path| path.ends_with(&format!(".{final_ext}")));
    let (rel_path, file_name) = match restore_in_place {
        Some(path) => (
            path.to_string(),
            path.rsplit('/').next().unwrap_or(path).to_string(),
        ),
        None => {
            let now = chrono::Utc::now();
            let file_name = upload_file_name(now, uuid::Uuid::new_v4(), &final_ext);
            // chrono 的 DelayedFormat 实现 Display，可直接进 format!，省掉中间 String。
            (
                format!("{}/{}", now.format("%Y/%m/%d"), file_name),
                file_name,
            )
        }
    };
    let file_path = format!("uploads/{rel_path}");

    if let Some(dir) = std::path::Path::new(&file_path).parent() {
        if let Err(e) = tokio::fs::create_dir_all(dir).await {
            return Err(UploadError::internal(e, "create dir"));
        }
    }
    // 先写临时文件再改名：并发补写同一路径时，读者看不到写了一半的文件。
    let tmp_path = format!("{file_path}.{}.tmp", uuid::Uuid::new_v4());
    if let Err(e) = tokio::fs::write(&tmp_path, &final_data).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(UploadError::internal(e, "write file"));
    }
    if let Err(e) = tokio::fs::rename(&tmp_path, &file_path).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(UploadError::internal(e, "write file"));
    }

    tracing::info!("Image uploaded: {} ({} bytes)", file_path, final_data.len());

    // 7. 注册或复用同内容素材，原子返回最终元数据；并发落败者删除自己落盘的文件。
    //    幽灵记录（$10 为其原路径）改指向本次文件：扩展名变了无法原地补写时也能恢复可用。
    let registered: Result<tokio_postgres::Row, UploadError> = async {
        let client = crate::db::pool::get_conn()
            .await
            .map_err(|e| UploadError::internal(e, "register conn"))?;
        client.query_one(
            "INSERT INTO assets (id, path, filename, mime, size_bytes, width, height, content_hash, alt)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULLIF($9, ''))
             ON CONFLICT (content_hash) DO UPDATE SET
                 created_at = NOW(), updated_at = NOW(),
                 alt = CASE WHEN $9::text IS NULL THEN assets.alt ELSE NULLIF($9, '') END,
                 path = CASE WHEN assets.path = $10::text THEN EXCLUDED.path ELSE assets.path END,
                 mime = CASE WHEN assets.path = $10::text THEN EXCLUDED.mime ELSE assets.mime END,
                 size_bytes = CASE WHEN assets.path = $10::text
                     THEN EXCLUDED.size_bytes ELSE assets.size_bytes END,
                 width = CASE WHEN assets.path = $10::text THEN EXCLUDED.width ELSE assets.width END,
                 height = CASE WHEN assets.path = $10::text THEN EXCLUDED.height ELSE assets.height END
             RETURNING id, path, mime, width, height, alt",
            &[&uuid::Uuid::new_v4(), &rel_path,
              &original_filename.unwrap_or_else(|| file_name.clone()), &final_mime,
              &(final_data.len() as i64), &(img_width as i32), &(img_height as i32),
              &content_hash, &alt, &missing_path],
        ).await.map_err(|e| UploadError::internal(e, "register asset"))
    }.await;

    match registered {
        Ok(row) => {
            let reused = row.get::<_, String>("path") != rel_path;
            if reused {
                let _ = tokio::fs::remove_file(&file_path).await;
            }
            Ok(upload_outcome(&row, reused))
        }
        Err(e) => {
            // 登记失败：补偿删除已落盘文件。原地补写的文件就是该记录本该有的内容，保留。
            if restore_in_place.is_none() {
                let _ = tokio::fs::remove_file(&file_path).await;
            }
            Err(e)
        }
    }
}

/// 落盘文件名：`HHMMSS.<uuid>.<ext>`（UTC 时分秒 + 连字符 UUID，不含空格）。
fn upload_file_name(now: chrono::DateTime<chrono::Utc>, id: uuid::Uuid, ext: &str) -> String {
    format!("{}.{}.{}", now.format("%H%M%S"), id, ext)
}

fn upload_outcome(row: &tokio_postgres::Row, reused: bool) -> UploadOutcome {
    UploadOutcome {
        url: format!("/uploads/{}", row.get::<_, String>("path")),
        asset_id: row.get::<_, uuid::Uuid>("id").to_string(),
        alt: row.get("alt"),
        reused,
        width: row.get::<_, i32>("width") as u32,
        height: row.get::<_, i32>("height") as u32,
        mime: row.get("mime"),
    }
}

/// 从 magic bytes 检测 MIME 类型（不信任客户端声明的扩展名/Content-Type）。
pub(crate) fn detect_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "bin",
    }
}

fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "image/webp",
    }
}

/// 解码验证 GIF/WebP 原始字节，确保不是伪造扩展名的恶意文件。
fn validate_raw_image(data: &[u8], mime_type: &str) -> bool {
    match mime_type {
        "image/webp" => crate::infra::webp::decode(data).is_ok(),
        "image/gif" => image::load_from_memory(data).is_ok(),
        _ => true,
    }
}

/// 转码核心（同步）：GIF/WebP 保持原格式，JPEG/PNG 解码验真后尝试转 WebP（更小才采用）。
/// 损坏的 JPEG/PNG 拒绝入库，不再静默回退保存原始损坏字节。
fn transcode_image_blocking(
    data: &[u8],
    mime: &'static str,
    is_gif: bool,
    is_webp: bool,
) -> Result<(Vec<u8>, String), UploadError> {
    if is_gif {
        return Ok((data.to_vec(), "gif".to_string()));
    }
    if is_webp {
        return Ok((data.to_vec(), "webp".to_string()));
    }

    // JPEG/PNG → 完整解码验真并尝试转 WebP。
    let format = match mime {
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/png" => image::ImageFormat::Png,
        _ => image::ImageFormat::Jpeg,
    };
    let cursor = std::io::Cursor::new(data);
    let mut reader = image::ImageReader::with_format(cursor, format);
    reader.limits(crate::api::image::image_reader_limits());

    match reader.decode() {
        Ok(img) => {
            let config = crate::config::webp();
            match crate::infra::webp::encode(&img, config.quality, config.method as u8) {
                Ok(webp_data) if webp_data.len() < data.len() => {
                    tracing::info!(
                        "WebP conversion: {}x{} {} -> {} bytes",
                        img.width(),
                        img.height(),
                        data.len(),
                        webp_data.len()
                    );
                    Ok((webp_data, "webp".to_string()))
                }
                Ok(_) => {
                    // WebP 更大，保留原格式。
                    Ok((data.to_vec(), mime_to_ext(mime).to_string()))
                }
                Err(e) => {
                    tracing::warn!("WebP encode failed ({}), keeping original", e);
                    Ok((data.to_vec(), mime_to_ext(mime).to_string()))
                }
            }
        }
        // 区分解码内存/尺寸超限与文件损坏，避免将超限误报为损坏。
        Err(image::ImageError::Limits(e)) => {
            tracing::warn!("Uploaded image exceeded decoder limits ({}), rejecting", e);
            Err(UploadError::Oversized)
        }
        Err(e) => {
            tracing::warn!("Failed to decode uploaded image ({}), rejecting", e);
            Err(UploadError::Corrupt)
        }
    }
}

/// 在阻塞线程中执行转码与解码验真，避免阻塞 async 运行时。
async fn transcode(
    data: bytes::Bytes,
    mime: &'static str,
    is_gif: bool,
    is_webp: bool,
) -> Result<(Vec<u8>, String), UploadError> {
    tokio::task::spawn_blocking(move || transcode_image_blocking(&data, mime, is_gif, is_webp))
        .await
        .map_err(|e| UploadError::internal(e, "transcode task"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn multipart_body(data: &[u8], alt: &str, alt_first: bool, duplicate: bool) -> Vec<u8> {
        let alt_part = format!(
            "--test-boundary\r\nContent-Disposition: form-data; name=\"alt\"\r\n\r\n{alt}\r\n"
        )
        .into_bytes();
        let mut file_part = b"--test-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
        file_part.extend_from_slice(data);
        file_part.extend_from_slice(b"\r\n");
        let mut out = Vec::new();
        if alt_first {
            out.extend_from_slice(&alt_part);
        }
        out.extend_from_slice(&file_part);
        if duplicate {
            out.extend_from_slice(&file_part);
        }
        if !alt_first {
            out.extend_from_slice(&alt_part);
        }
        out.extend_from_slice(b"--test-boundary--\r\n");
        out
    }

    async fn post_multipart(
        http: &reqwest::Client,
        addr: SocketAddr,
        token: Option<&str>,
        body: Vec<u8>,
    ) -> reqwest::Response {
        let mut req = http
            .post(format!("http://{addr}/upload"))
            .header(
                "content-type",
                "multipart/form-data; boundary=test-boundary",
            )
            .body(body);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        req.send().await.unwrap()
    }

    /// Uses the same disposable database as the private article workflow test.
    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn upload_metadata_database_and_http() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(upload_metadata_database_and_http_impl());
    }

    async fn upload_metadata_database_and_http_impl() {
        let (_guard, client) = crate::db::fresh_db("ygg_mcp_test", "").await;
        let owner = client
            .query_opt("SELECT id FROM users WHERE role = 'admin'", &[])
            .await
            .unwrap();
        let user_id: i32 = match owner {
            Some(row) => row.get(0),
            None => client
                .query_one(
                    "INSERT INTO users (username, email, password_hash, role) VALUES ('upload-test', 'upload@test.invalid', 'unused', 'admin') RETURNING id",
                    &[],
                )
                .await
                .unwrap()
                .get(0),
        };
        let nonce = uuid::Uuid::new_v4();
        let color = nonce.as_bytes();
        let image = image::RgbaImage::from_fn(64, 64, |x, _| {
            image::Rgba([color[x as usize % 16], color[1], color[2], 255])
        });
        let data = bytes::Bytes::from(encode_with(
            &image::DynamicImage::ImageRgba8(image),
            image::ImageFormat::Png,
        ));
        let upload = |name: Option<&str>, alt: Option<&str>| {
            process_image_upload(
                data.clone(),
                name.map(str::to_string),
                alt.map(str::to_string),
                MAX_FILE_SIZE,
            )
        };
        let (a, b) = tokio::join!(
            upload(Some("test.png"), Some("  首次图片  ")),
            upload(Some("test.png"), Some("  首次图片  ")),
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(
            (&a.asset_id, &a.url, &a.mime),
            (&b.asset_id, &b.url, &b.mime)
        );
        assert_ne!(a.reused, b.reused);
        assert_eq!(a.alt.as_deref(), Some("首次图片"));
        let reused = upload(None, None).await.unwrap();
        assert_eq!(
            (&reused.asset_id, &reused.alt, &reused.mime),
            (&a.asset_id, &a.alt, &a.mime)
        );

        let id = uuid::Uuid::parse_str(&a.asset_id).unwrap();
        let stored = client
            .query_one("SELECT alt, mime FROM assets WHERE id = $1", &[&id])
            .await
            .unwrap();
        assert_eq!(stored.get::<_, Option<String>>(0), a.alt);
        assert_eq!(stored.get::<_, String>(1), a.mime);

        // 幽灵记录：DB 有行、磁盘缺文件时，重传用本次字节按原路径补回文件，URL 不变。
        let disk_path = a.url.trim_start_matches('/').to_string();
        tokio::fs::remove_file(&disk_path).await.unwrap();
        let restored = upload(None, None).await.unwrap();
        assert_eq!((&restored.asset_id, &restored.url), (&a.asset_id, &a.url));
        assert!(!restored.reused);
        assert!(tokio::fs::try_exists(&disk_path).await.unwrap());
        assert!(upload(None, None).await.unwrap().reused);

        // 原路径扩展名与本次转码结果不同，无法原地补写：记录改指向新文件。
        let ghost = "2000/01/01/000000.ghost.bin";
        let original_path = a.url.trim_start_matches("/uploads/").to_string();
        client
            .execute("UPDATE assets SET path = $2 WHERE id = $1", &[&id, &ghost])
            .await
            .unwrap();
        tokio::fs::remove_file(&disk_path).await.unwrap();
        let moved = upload(None, None).await.unwrap();
        assert_eq!(moved.asset_id, a.asset_id);
        assert!(!moved.reused);
        assert_ne!(moved.url, format!("/uploads/{ghost}"));
        let moved_path = moved.url.trim_start_matches('/');
        assert!(tokio::fs::try_exists(moved_path).await.unwrap());
        // 挪回原路径，后续断言与清理沿用 a.url。
        tokio::fs::rename(moved_path, &disk_path).await.unwrap();
        client
            .execute(
                "UPDATE assets SET path = $2 WHERE id = $1",
                &[&id, &original_path],
            )
            .await
            .unwrap();

        // 验证实际 multipart 解析、bearer 鉴权与序列化响应。
        let token = format!("ygg_{nonce}");
        client
            .execute(
                "INSERT INTO mcp_tokens (id, user_id, name, scope, token_enc, token_hash) VALUES ($1, $2, 'upload-test', 'write', 'unused', $3)",
                &[&nonce, &user_id, &crate::mcp::auth::hash_token(&token)],
            )
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().route("/upload", axum::routing::post(mcp_upload_image));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let http = reqwest::Client::new();
        let post = |tok, alt, first, dup| {
            post_multipart(&http, addr, tok, multipart_body(&data, alt, first, dup))
        };
        let db_alt = || async {
            client
                .query_one("SELECT alt FROM assets WHERE id = $1", &[&id])
                .await
                .unwrap()
                .get::<_, Option<String>>(0)
        };

        for (alt, alt_first) in [("  HTTP 图片  ", true), ("   ", false)] {
            let response = post(Some(token.as_str()), alt, alt_first, false).await;
            let status = response.status();
            let text = response.text().await.unwrap();
            assert_eq!(status, StatusCode::OK, "{text}");
            let result: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(
                (&result["asset_id"], &result["mime"]),
                (&json!(a.asset_id), &json!(a.mime))
            );
            let expected = (!alt.trim().is_empty()).then(|| alt.trim().to_string());
            assert_eq!(result["alt"], serde_json::to_value(&expected).unwrap());
            assert_eq!(db_alt().await, expected);
        }
        assert_eq!(
            post(Some(&token), "rejected", false, true).await.status(),
            StatusCode::BAD_REQUEST
        );
        assert!(db_alt().await.is_none());
        assert_eq!(
            post(None, "unauthorized", true, false).await.status(),
            StatusCode::UNAUTHORIZED
        );

        server.abort();
        client
            .execute("DELETE FROM mcp_tokens WHERE id = $1", &[&nonce])
            .await
            .unwrap();
        client
            .execute("DELETE FROM assets WHERE id = $1", &[&id])
            .await
            .unwrap();
        tokio::fs::remove_file(a.url.trim_start_matches('/'))
            .await
            .unwrap();
    }

    fn encode_with(img: &image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn encode_jpeg(img: &image::DynamicImage, quality: u8) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(img)
            .unwrap();
        out
    }

    /// 平滑渐变：有损 WebP 明显小于 PNG 与高质量 JPEG。
    fn gradient_image() -> image::DynamicImage {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(128, 128, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 2) as u8, (x + y) as u8])
        }))
    }

    /// 确定性伪随机噪声：低质量 JPEG 很小，解码后重编码为 WebP 反而更大。
    fn noise_image() -> image::DynamicImage {
        let mut seed: u32 = 0x2545_f491;
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 64, |_, _| {
            let mut px = [0u8; 3];
            for c in &mut px {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *c = (seed >> 24) as u8;
            }
            image::Rgb(px)
        }))
    }

    #[test]
    fn transcode_rules() {
        let grad = gradient_image();
        let gif = encode_with(&grad, image::ImageFormat::Gif);
        assert_eq!(
            transcode_image_blocking(&gif, "image/gif", true, false).unwrap(),
            (gif, "gif".into())
        );

        let webp = crate::infra::webp::encode(&grad, 85.0, 2).unwrap();
        assert_eq!(
            transcode_image_blocking(&webp, "image/webp", false, true).unwrap(),
            (webp, "webp".into())
        );

        for (raw, mime) in [
            (encode_with(&grad, image::ImageFormat::Png), "image/png"),
            (encode_jpeg(&grad, 90), "image/jpeg"),
        ] {
            let (data, ext) = transcode_image_blocking(&raw, mime, false, false).unwrap();
            assert_eq!(ext, "webp");
            assert!(data.len() < raw.len());
            assert_eq!(detect_mime(&data), Some("image/webp"));
        }

        let jpeg = encode_jpeg(&noise_image(), 10);
        assert_eq!(
            transcode_image_blocking(&jpeg, "image/jpeg", false, false).unwrap(),
            (jpeg, "jpg".into())
        );

        // 损坏的 JPEG/PNG 必须拒绝，不得静默保留原字节。
        let corrupt_png = b"\x89PNG\r\n\x1a\nnot-a-valid-png-body";
        assert!(matches!(
            transcode_image_blocking(corrupt_png, "image/png", false, false),
            Err(UploadError::Corrupt)
        ));
    }

    #[test]
    fn upload_file_name_and_webp_roundtrip() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-22T08:09:10Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let id = uuid::Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        let name = upload_file_name(now, id, "webp");
        assert_eq!(name, "080910.01234567-89ab-cdef-0123-456789abcdef.webp");
        assert!(!name.contains(' '));

        let rgb =
            crate::infra::webp::encode(&image::DynamicImage::new_rgb8(10, 10), 85.0, 4).unwrap();
        assert!(!rgb.is_empty());
        let rgba =
            crate::infra::webp::encode(&image::DynamicImage::new_rgba8(2, 2), 85.0, 4).unwrap();
        assert!(crate::infra::webp::decode(&rgba).is_ok());
    }

    #[test]
    fn mime_ext_and_magic_detection_cases() {
        for (mime, ext) in [
            ("image/jpeg", "jpg"),
            ("image/png", "png"),
            ("image/gif", "gif"),
            ("image/webp", "webp"),
        ] {
            assert_eq!(mime_to_ext(mime), ext);
            assert_eq!(mime_for_ext(ext), mime);
        }
        for unknown in ["image/avif", "application/octet-stream"] {
            assert_eq!(mime_to_ext(unknown), "bin");
        }

        let cases: &[(&[u8], Option<&str>)] = &[
            (&[0xFF, 0xD8, 0xFF, 0xE0], Some("image/jpeg")),
            (&[0x89, 0x50], None),
            (
                &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A],
                Some("image/png"),
            ),
            (&[0xFF, 0xD8], None),
            (b"GIF89a", Some("image/gif")),
            (b"GIF87a", Some("image/gif")),
            (b"GIF90a", None),
            (&b"RIFF\x00\x00\x00\x00WEBPVP8 "[..12], Some("image/webp")),
            (b"hello world", None),
            (&[], None),
        ];
        for &(bytes, expected) in cases {
            assert_eq!(detect_mime(bytes), expected);
        }
    }

    #[tokio::test]
    async fn process_image_upload_respects_dynamic_max_bytes() {
        let data = bytes::Bytes::from_static(&[0u8; 64]);
        let err = process_image_upload(data, None, None, 32)
            .await
            .unwrap_err();
        assert!(matches!(err, UploadError::TooLarge(32)));
        let (status, Json(body)) = err.into_http_error();
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(body["success"], false);
        assert!(body["error"].as_str().unwrap().contains("32"));

        let (status, Json(body)) = too_large_error(12 * 1024 * 1024);
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(body["error"], "文件超过大小限制（上限 12MB）");

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_LENGTH,
            (2 * 1024 * 1024 + IMAGE_MULTIPART_SLACK + 1)
                .to_string()
                .parse()
                .unwrap(),
        );
        let (status, _) = check_content_length(&headers, 2 * 1024 * 1024).unwrap_err();
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        headers.insert(
            axum::http::header::CONTENT_LENGTH,
            (2 * 1024 * 1024 + IMAGE_MULTIPART_SLACK)
                .to_string()
                .parse()
                .unwrap(),
        );
        assert!(check_content_length(&headers, 2 * 1024 * 1024).is_ok());
    }

    #[tokio::test]
    async fn read_field_limited_rejects_oversized_multipart_stream() {
        use axum::body::Body;
        use axum::http::Request;
        use axum::response::IntoResponse;
        use tower::ServiceExt;

        async fn handler(mut multipart: Multipart) -> axum::response::Response {
            let mut field = multipart.next_field().await.unwrap().unwrap();
            match read_field_limited(&mut field, 16, "Test").await {
                Ok(bytes) => (StatusCode::OK, bytes).into_response(),
                Err(err) => err.into_response(),
            }
        }

        let app = axum::Router::new().route("/upload", axum::routing::post(handler));
        let send = |payload: &[u8]| {
            let body = multipart_body(payload, "", false, false);
            let req = Request::builder()
                .method("POST")
                .uri("/upload")
                .header(
                    "content-type",
                    "multipart/form-data; boundary=test-boundary",
                )
                .body(Body::from(body))
                .unwrap();
            app.clone().oneshot(req)
        };

        let ok = send(&[1u8; 16]).await.unwrap();
        assert_eq!(ok.status(), StatusCode::OK);

        let too_big = send(&[2u8; 17]).await.unwrap();
        assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let body = axum::body::to_bytes(too_big.into_body(), 4096)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["success"], false);
        assert!(json["error"].as_str().unwrap().contains("16"));
    }
}
