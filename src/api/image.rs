//! 图片服务的 Axum 处理器与处理流水线。
//!
//! 支持按宽度/高度、缩略图、旋转角度、输出格式/质量动态处理图片，
//! 使用内存（moka）+ 磁盘两级缓存加速响应。
//! WebP 编解码走 `zenwebp`（`image` crate 未启用 WebP feature）。

use axum::{
    extract::{ConnectInfo, Extension, Path, Query},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use moka::future::Cache;
use moka::sync::Cache as SyncCache;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::LazyLock;

use crate::config::{MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS};
use crate::utils::server::matches_if_none_match;
const DEFAULT_JPEG_QUALITY: u8 = 85;

#[derive(Debug, Clone)]
/// 图片字节与对应的响应头。派生图复用同一份内容摘要，命中内存时无需读取正文。
struct CachedImage {
    data: Bytes,
    content_type: HeaderValue,
    etag: HeaderValue,
}

impl CachedImage {
    fn new(data: Bytes, content_type: HeaderValue) -> Self {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(&data);
        let etag = HeaderValue::from_str(&format!("\"{}\"", hex::encode(&hash[..16])))
            .expect("图片 ETag 仅含十六进制字符和双引号");
        Self {
            data,
            content_type,
            etag,
        }
    }

    fn response(self, cache_control: &'static str, headers: &HeaderMap) -> Response {
        let (status, body) = if matches_if_none_match(headers, &self.etag) {
            (StatusCode::NOT_MODIFIED, Bytes::new())
        } else {
            (StatusCode::OK, self.data)
        };
        (
            status,
            [
                (header::CONTENT_TYPE, self.content_type),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(cache_control),
                ),
                (header::ETAG, self.etag),
                (
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ),
            ],
            body,
        )
            .into_response()
    }
}

static IMAGE_CACHE: LazyLock<Cache<String, CachedImage>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(100)
        .time_to_idle(std::time::Duration::from_secs(300))
        .build()
});

/// 图片处理（解码/缩放/编码）的全局并发上限。
///
/// 取 CPU 核数 clamp 到 [2, 8]：单图处理大致单线程吃满一个核，下限保证小
/// 机型吞吐，上限防止突发缓存 miss 同时分配过多大缓冲（单图最坏约
/// MAX_IMAGE_PIXELS×4 字节瞬时内存）。只约束并发、不拒绝请求：超出许可
/// 的 miss 排队等待；配合按 miss 计费的限流器，排队长度有界。
static IMAGE_PROCESSING_PERMITS: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(2);
    tokio::sync::Semaphore::new(cores.clamp(2, 8))
});

#[derive(Debug, Deserialize, Clone, Hash, Eq, PartialEq, Default)]
/// 图片处理查询参数。
pub struct ImageParams {
    /// 限制最大宽度。
    pub w: Option<u32>,
    /// 限制最大高度。
    pub h: Option<u32>,
    /// 缩略图尺寸，格式 `WxH`。
    pub thumb: Option<String>,
    /// 旋转角度，仅允许 0/90/180/270。
    pub rotate: Option<u16>,
    /// 输出格式：`jpeg`/`jpg`、`png`、`webp`。
    pub format: Option<String>,
    /// 输出质量，范围 1-100。
    pub quality: Option<u8>,
}

impl ImageParams {
    fn is_empty(&self) -> bool {
        self.w.is_none()
            && self.h.is_none()
            && self.thumb.is_none()
            && self.rotate.is_none()
            && self.format.is_none()
            && self.quality.is_none()
    }

    fn is_resize_noop(&self, width: u32, height: u32) -> bool {
        (self.w.is_some() || self.h.is_some())
            && self.w.is_none_or(|w| width <= w)
            && self.h.is_none_or(|h| height <= h)
            && self.thumb.is_none()
            && self.rotate.is_none()
            && self.format.is_none()
            && self.quality.is_none()
    }

    fn cache_key(&self, path: &str) -> String {
        use std::fmt::Write as _;
        let mut key = String::with_capacity(path.len() + 64);
        key.push_str(path);
        if let Some(w) = self.w {
            let _ = write!(key, "|w={}", w);
        }
        if let Some(h) = self.h {
            let _ = write!(key, "|h={}", h);
        }
        if let Some(ref thumb) = self.thumb {
            let _ = write!(key, "|thumb={}", thumb);
        }
        if let Some(r) = self.rotate {
            let _ = write!(key, "|rotate={}", r);
        }
        if let Some(ref fmt) = self.format {
            let _ = write!(key, "|format={}", fmt);
        }
        if let Some(q) = self.quality {
            let _ = write!(key, "|quality={}", q);
        }
        key
    }

    /// 校验参数合法性，返回 HTTP 400 状态码表示非法。
    fn validate(&self) -> Result<(), StatusCode> {
        if let Some(dim) = self.w {
            if dim == 0 || dim > *MAX_IMAGE_DIMENSION {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if let Some(dim) = self.h {
            if dim == 0 || dim > *MAX_IMAGE_DIMENSION {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if let Some(r) = self.rotate {
            if !matches!(r, 0 | 90 | 180 | 270) {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if let Some(ref fmt) = self.format {
            if !matches!(fmt.to_lowercase().as_str(), "jpeg" | "jpg" | "png" | "webp") {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if let Some(ref thumb) = self.thumb {
            let parts: Vec<&str> = thumb.split('x').collect();
            if parts.len() != 2 {
                return Err(StatusCode::BAD_REQUEST);
            }
            let tw: u32 = parts[0].parse().map_err(|_| StatusCode::BAD_REQUEST)?;
            let th: u32 = parts[1].parse().map_err(|_| StatusCode::BAD_REQUEST)?;
            if tw == 0 || th == 0 || tw > *MAX_IMAGE_DIMENSION || th > *MAX_IMAGE_DIMENSION {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if let Some(q) = self.quality {
            if q == 0 || q > 100 {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        Ok(())
    }
}

fn detect_format(path: &str) -> ImageFmt {
    // 仅对路径后缀做大小写不敏感匹配，避免 to_lowercase() 对整条路径的 String 分配。
    // path 形如 `uploads/2026/06/22/abc.webp`，rsplit('.') 取最后一段后缀即可。
    let ext = path.rsplit('.').next().unwrap_or("");
    if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        ImageFmt::Jpeg
    } else if ext.eq_ignore_ascii_case("png") {
        ImageFmt::Png
    } else if ext.eq_ignore_ascii_case("webp") {
        ImageFmt::WebP
    } else if ext.eq_ignore_ascii_case("gif") {
        ImageFmt::Gif
    } else {
        ImageFmt::Jpeg
    }
}

/// detect_format 的轻量返回类型，避免在热路径上构造 image::ImageFormat。
type ImageFmt = image::ImageFormat;

fn content_type(format: image::ImageFormat) -> HeaderValue {
    match format {
        image::ImageFormat::Jpeg => HeaderValue::from_static("image/jpeg"),
        image::ImageFormat::Png => HeaderValue::from_static("image/png"),
        image::ImageFormat::WebP => HeaderValue::from_static("image/webp"),
        image::ImageFormat::Gif => HeaderValue::from_static("image/gif"),
        _ => HeaderValue::from_static("application/octet-stream"),
    }
}

fn check_image_dimensions(width: u32, height: u32) -> Result<(), StatusCode> {
    if width == 0 || height == 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > u64::from(*MAX_IMAGE_PIXELS) {
        tracing::warn!(
            "Image dimensions too large: {}x{} ({} pixels, max {})",
            width,
            height,
            pixels,
            *MAX_IMAGE_PIXELS
        );
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(())
}

/// 仅读取 header 校验上传图片的尺寸/像素是否超限，并返回 (width, height)。
///
/// - 输入是原始字节 + MIME,内部按 MIME 分发只解析 header 拿尺寸(不解码像素)
/// - 返回带友好中文提示的 `&'static str`(供上传接口直接回给用户)
///
/// 上传入口三种格式在此统一拦截至尺寸上限;WebP 走 `zenwebp` header,
/// JPEG/PNG/GIF 走 `image` crate 的 `into_dimensions`(均只读 header)。
/// 尺寸随结果返回，供 `upload_image` 校验通过后直接写入 assets 表，避免二次解析。
pub(crate) fn upload_dimensions(data: &[u8], mime_type: &str) -> Result<(u32, u32), &'static str> {
    let dims = read_dimensions_by_mime(data, mime_type)?;
    let (width, height) = dims;
    if width == 0 || height == 0 {
        return Err("图片文件损坏或格式不正确");
    }
    let pixels = u64::from(width) * u64::from(height);
    let max_dim = *MAX_IMAGE_DIMENSION;
    let max_pixels = *MAX_IMAGE_PIXELS;
    if width > max_dim || height > max_dim || pixels > u64::from(max_pixels) {
        tracing::warn!(
            "Uploaded image too large: {}x{} ({} pixels, max {}x{} / {} pixels)",
            width,
            height,
            pixels,
            max_dim,
            max_dim,
            max_pixels
        );
        return Err("图片尺寸过大,请压缩后再上传");
    }
    Ok(dims)
}

/// 按 MIME 只读 header 拿 (width, height)。失败返回损坏错误。
fn read_dimensions_by_mime(data: &[u8], mime_type: &str) -> Result<(u32, u32), &'static str> {
    match mime_type {
        "image/webp" => read_webp_dimensions(data).ok_or("图片文件损坏或格式不正确"),
        "image/jpeg" | "image/png" | "image/gif" => {
            let format = match mime_type {
                "image/jpeg" => image::ImageFormat::Jpeg,
                "image/png" => image::ImageFormat::Png,
                _ => image::ImageFormat::Gif,
            };
            read_image_dimensions(data, format).ok_or("图片文件损坏或格式不正确")
        }
        // 上游已用 ALLOWED_MIME_TYPES 白名单拦截,理论不到这里
        _ => Err("图片文件损坏或格式不正确"),
    }
}

/// 手动解析 WebP RIFF header 拿尺寸（前 30 字节即够，不调用全解码器）。
///
/// [`get_image_dimensions`] 只读 64 KiB 前缀；全解码器构造时会扫描所有 VP8X chunk，
/// 面对 > 64 KiB 的 VP8X WebP 截断缓冲会失败，因此直接解析前 30 字节内的三种子格式：
/// - `VP8 `（lossy）：至少 30 字节，byte 26-27 width、28-29 height，`u16_le & 0x3FFF`
/// - `VP8L`（lossless）：至少 25 字节且 byte 20 为 `0x2f`，byte 21-24 为 `u32_le`，
///   `width = (h & 0x3FFF) + 1`、`height = ((h >> 14) & 0x3FFF) + 1`（范围 1..=16384）
/// - `VP8X`（extended）：至少 30 字节，byte 24-26 / 27-29 各为 24-bit LE，`+1` 得画布尺寸
fn read_webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 16 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let dims = match &data[12..16] {
        b"VP8 " => {
            if data.len() < 30 {
                return None;
            }
            // lossy：byte 26-27 / 28-29 为 u16_le，低 14 位是尺寸（高 2 位是缩放系数）。
            let w = u16::from_le_bytes([data[26], data[27]]) & 0x3FFF;
            let h = u16::from_le_bytes([data[28], data[29]]) & 0x3FFF;
            (w as u32, h as u32)
        }
        b"VP8L" => {
            // lossless：byte 20 为签名 0x2f，byte 21-24 为 u32_le bitstream header。
            if data.len() < 25 || data[20] != 0x2f {
                return None;
            }
            let h = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
            ((h & 0x3FFF) + 1, ((h >> 14) & 0x3FFF) + 1)
        }
        b"VP8X" => {
            if data.len() < 30 {
                return None;
            }
            // extended：byte 24-26 / 27-29 各为 24-bit LE，+1 得画布尺寸。
            let w = u32::from_le_bytes([data[24], data[25], data[26], 0]) + 1;
            let h = u32::from_le_bytes([data[27], data[28], data[29], 0]) + 1;
            (w, h)
        }
        _ => return None,
    };
    if dims.0 == 0 || dims.1 == 0 {
        return None;
    }
    Some(dims)
}

/// 读 image crate 支持格式（jpeg/png/gif）的 header 拿尺寸。
fn read_image_dimensions(data: &[u8], format: image::ImageFormat) -> Option<(u32, u32)> {
    let reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    reader.into_dimensions().ok()
}

/// 构造统一的 image::Limits（宽度/高度/分配上限），供 upload 与 image serving 共享。
pub(crate) fn image_reader_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(*MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(*MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(*MAX_IMAGE_PIXELS as u64 * 4 + 1024 * 1024);
    limits
}

/// 仅扫描容器 header 检测多帧动图（WebP `ANMF` / GIF `NETSCAPE2.0`），不做像素解码。
/// 单帧解码管线会丢帧，因此在处理入口识别后原样返回。
fn is_animated_image(data: &[u8], format: image::ImageFormat) -> bool {
    match format {
        image::ImageFormat::WebP => {
            // RIFF(4)+size(4)+WEBP(4)=12 字节签名；逐 chunk 扫描 FourCC+size。
            // Animated WebP 必有 VP8X + ANIM + 至少一个 ANMF。
            data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" && {
                let mut pos = 12;
                let mut found = false;
                while pos + 8 <= data.len() {
                    let fourcc = &data[pos..pos + 4];
                    let chunk_size = u32::from_le_bytes([
                        data[pos + 4],
                        data[pos + 5],
                        data[pos + 6],
                        data[pos + 7],
                    ]) as usize;
                    if fourcc == b"ANMF" {
                        found = true;
                        break;
                    }
                    // chunk 体 2 字节对齐（RIFF 规范），checked_add 防止畸形极大 chunk_size 溢出死循环。
                    let Some(next) = chunk_size
                        .checked_add(1)
                        .map(|n| n & !1)
                        .and_then(|padded| pos.checked_add(8)?.checked_add(padded))
                    else {
                        break;
                    };
                    pos = next;
                }
                found
            }
        }
        image::ImageFormat::Gif => {
            // 动画 GIF 的标志是 NETSCAPE2.0 应用扩展块（循环控制）。
            // 块结构：0x21(扩展) 0xFF(应用) 0x0B(块大小) "NETSCAPE2.0" ...
            const NETSCAPE: &[u8] = b"\x21\xff\x0bNETSCAPE2.0";
            data.windows(NETSCAPE.len()).any(|w| w == NETSCAPE)
        }
        _ => false,
    }
}

fn process_image(
    img: image::DynamicImage,
    params: &ImageParams,
    original_format: image::ImageFormat,
) -> Result<(Vec<u8>, HeaderValue), StatusCode> {
    let mut img = img;

    // Rotate first, then resize
    if let Some(degrees) = params.rotate {
        img = match degrees {
            90 => img.rotate90(),
            180 => img.rotate180(),
            270 => img.rotate270(),
            _ => img,
        };
    }

    // Resize by max dimensions (keep aspect ratio)
    if params.w.is_some() || params.h.is_some() {
        let max_w = params.w.unwrap_or(img.width());
        let max_h = params.h.unwrap_or(img.height());
        if img.width() > max_w || img.height() > max_h {
            img = img.resize(max_w, max_h, image::imageops::FilterType::Lanczos3);
        }
    }

    // Thumbnail: fit-in-box (same semantics as resize, but both dimensions required)
    if let Some(ref thumb_spec) = params.thumb {
        let parts: Vec<&str> = thumb_spec.split('x').collect();
        if parts.len() == 2 {
            let tw: u32 = parts[0].parse().map_err(|_| StatusCode::BAD_REQUEST)?;
            let th: u32 = parts[1].parse().map_err(|_| StatusCode::BAD_REQUEST)?;
            if tw > 0 && th > 0 && tw <= *MAX_IMAGE_DIMENSION && th <= *MAX_IMAGE_DIMENSION {
                img = img.thumbnail(tw, th);
            }
        }
    }

    // Output format (case-insensitive)
    let output_format = match params.format.as_deref().map(str::to_lowercase).as_deref() {
        Some("webp") => image::ImageFormat::WebP,
        Some("png") => image::ImageFormat::Png,
        Some("jpeg") | Some("jpg") => image::ImageFormat::Jpeg,
        _ => original_format,
    };

    let quality = params.quality.unwrap_or(DEFAULT_JPEG_QUALITY);

    let mut buf = std::io::Cursor::new(Vec::new());
    match output_format {
        image::ImageFormat::Jpeg => {
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
            img.write_with_encoder(encoder)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
        image::ImageFormat::WebP => {
            let config = crate::config::webp();
            let webp_quality = params.quality.map(|q| q as f32).unwrap_or(config.quality);
            let webp_data = crate::infra::webp::encode(&img, webp_quality, config.method as u8)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            buf = std::io::Cursor::new(webp_data);
        }
        _ => {
            img.write_to(&mut buf, output_format)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }

    let ct = content_type(output_format);
    Ok((buf.into_inner(), ct))
}

fn process_image_blocking(
    data: Vec<u8>,
    params: ImageParams,
    path: String,
) -> Result<(Vec<u8>, HeaderValue), StatusCode> {
    let original_format = detect_format(&path);

    // 动图绕过单帧解码→重编码管线，原样返回以保留全部帧并进入缓存。
    if is_animated_image(&data, original_format) {
        return Ok((data, content_type(original_format)));
    }
    let img = if original_format == image::ImageFormat::WebP {
        match crate::infra::webp::decode(&data) {
            Ok(img) => img,
            Err(e) => {
                // decode 失败不再降级返回原始字节（可能是构造的畸形文件，配合 nosniff
                // 构成内容混淆面），直接报错让上层返回 422（M3）。
                tracing::warn!("WebP decode failed ({}), rejecting", e);
                return Err(StatusCode::UNPROCESSABLE_ENTITY);
            }
        }
    } else {
        let cursor = std::io::Cursor::new(&data);
        let mut reader = image::ImageReader::with_format(cursor, original_format);
        reader.limits(image_reader_limits());
        match reader.decode() {
            Ok(img) => img,
            Err(e) => {
                tracing::warn!("Image decode failed ({}), rejecting", e);
                return Err(StatusCode::UNPROCESSABLE_ENTITY);
            }
        }
    };
    check_image_dimensions(img.width(), img.height())?;
    if params.is_resize_noop(img.width(), img.height()) {
        return Ok((data, content_type(original_format)));
    }

    process_image(img, &params, original_format)
}

/// 校验请求路径不会逃出 uploads 目录。
///
/// 两层校验：① 子串级拒绝 `..`/`\0`/绝对路径前缀；② 对已存在文件用 canonicalize
/// 确认解析后真实路径仍在 uploads 目录内（纵深防御，抵御符号链接等绕过）。
/// 文件不存在或 uploads 目录不存在时只做第一层校验（由后续 read 报 404）。
async fn is_path_safe(path: &str) -> bool {
    if path.is_empty()
        || path.contains("..")
        || path.contains('\0')
        || path.starts_with('/')
        || path.contains('\\')
        || path == ".cache"
        || path.starts_with(".cache/")
    {
        return false;
    }
    let candidate = std::path::Path::new("uploads").join(path);
    tokio::task::spawn_blocking(move || {
        let Ok(uploads_root) = std::fs::canonicalize("uploads") else {
            // uploads 目录不存在时，只靠第一层校验。
            return true;
        };
        // 文件不存在时，交由后续读取报 404。
        std::fs::canonicalize(candidate).map_or(true, |resolved| resolved.starts_with(uploads_root))
    })
    .await
    .unwrap_or(false)
}

use axum::http::HeaderMap;

const CACHE_DIR: &str = "uploads/.cache";

/// 素材删除时清理其派生缓存。
///
/// - 内存处理缓存 `IMAGE_CACHE`：key 形如 `{path}|w=..|thumb=..`，按前缀批量失效；
/// - 尺寸缓存 `IMAGE_DIMENSIONS_CACHE`：key 即相对路径，直接失效。
///
/// 磁盘派生缓存（`uploads/.cache/cache_<sha256(key)>`）文件名是整 key 的哈希，
/// 无法按路径前缀枚举；这些死条目由 `image_cache_cleanup` 后台任务
/// 按容量/年龄回收，不在删除路径上处理。
pub async fn invalidate_asset_caches(rel_path: &str) {
    let prefix = format!("{}|", rel_path);
    // moka 的 invalidate_entries_if 是同步谓词求值，返回 Result（仅谓词 panic 时 Err）。
    let _ = IMAGE_CACHE.invalidate_entries_if(move |k, _| k.starts_with(&prefix));
    IMAGE_DIMENSIONS_CACHE.invalidate(rel_path);
}

/// 全量清理图片内存、尺寸与磁盘派生缓存。
///
/// 数据库恢复可能让同一路径对应不同的 assets/文件内容，不能只递增 SSR
/// generation；必须同时删除磁盘 `.cache`，否则缓存命中会返回恢复前的图片。
pub async fn invalidate_all_caches() {
    IMAGE_CACHE.invalidate_all();
    IMAGE_DIMENSIONS_CACHE.invalidate_all();
    if let Err(error) = tokio::fs::remove_dir_all(CACHE_DIR).await {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("Failed to clear image disk cache: {error}");
        }
    }
}

fn disk_cache_base(cache_key: &str) -> String {
    // 使用 SHA-256 生成稳定的磁盘缓存文件名，避免进程重启后 DefaultHasher 随机 seed
    // 导致旧缓存无法命中且文件无限累积。
    use sha2::Digest;
    let hash = sha2::Sha256::digest(cache_key.as_bytes());
    let hash_hex = hex::encode(hash);
    format!("{}/cache_{}", CACHE_DIR, hash_hex)
}

async fn read_disk_cache(cache_key: &str) -> Option<CachedImage> {
    let base = disk_cache_base(cache_key);
    // 必须同时读取 .dat 与 .ct；缺少 .ct 说明条目半写或被拆分清理，按未命中回源而非下发 octet-stream。
    let data = tokio::fs::read(format!("{}.dat", base)).await.ok()?;
    let ct_str = tokio::fs::read_to_string(format!("{}.ct", base))
        .await
        .ok()?;
    let content_type = HeaderValue::from_str(ct_str.trim()).ok()?;
    Some(CachedImage::new(Bytes::from(data), content_type))
}

async fn write_disk_cache(cache_key: &str, cached: &CachedImage) {
    let base = disk_cache_base(cache_key);
    if let Err(e) = tokio::fs::create_dir_all(CACHE_DIR).await {
        tracing::warn!("Failed to create cache dir: {:?}", e);
        return;
    }
    let ct_str = cached
        .content_type
        .to_str()
        .unwrap_or("application/octet-stream");

    // 原子写：唯一临时文件名防并发覆盖，且先发布 .ct 再发布 .dat，确保读者看到 .dat 时 .ct 已就绪。
    let nonce = uuid::Uuid::new_v4().simple();
    let dat_path = format!("{}.dat", base);
    let ct_path = format!("{}.ct", base);
    let dat_tmp = format!("{}.{}.dat.tmp", base, nonce);
    let ct_tmp = format!("{}.{}.ct.tmp", base, nonce);

    // 两个临时文件都写成功后才 rename；任一失败则清理半成品。
    let writes_ok = tokio::fs::write(&dat_tmp, &cached.data).await.is_ok()
        && tokio::fs::write(&ct_tmp, ct_str).await.is_ok();

    if !writes_ok {
        let _ = tokio::fs::remove_file(&dat_tmp).await;
        let _ = tokio::fs::remove_file(&ct_tmp).await;
        tracing::warn!("Failed to write disk cache temp files at {}", base);
        return;
    }

    let rename_ct = tokio::fs::rename(&ct_tmp, &ct_path).await;
    let rename_dat = if rename_ct.is_ok() {
        tokio::fs::rename(&dat_tmp, &dat_path).await
    } else {
        Err(std::io::Error::other(
            "skipped dat rename after ct rename failed",
        ))
    };
    if rename_ct.is_err() || rename_dat.is_err() {
        // rename 失败：清理可能残留的临时文件，避免读到错配内容。
        let _ = tokio::fs::remove_file(&dat_tmp).await;
        let _ = tokio::fs::remove_file(&ct_tmp).await;
        tracing::warn!("Failed to atomically rename disk cache at {}", base);
    }
}

async fn load_processed_image(
    cache: &Cache<String, CachedImage>,
    cache_key: &str,
    path: String,
    params: ImageParams,
) -> Result<CachedImage, StatusCode> {
    cache
        .try_get_with_by_ref(cache_key, async {
            let semaphore: &'static tokio::sync::Semaphore = &IMAGE_PROCESSING_PERMITS;
            let permit = semaphore
                .acquire()
                .await
                .expect("图片处理信号量从不 close，acquire 不会失败");
            let data = tokio::fs::read(format!("uploads/{path}"))
                .await
                .map_err(|_| StatusCode::NOT_FOUND)?;
            // 许可随阻塞任务存活；取消请求不能提前释放仍在处理 CPU 工作的额度。
            let cached = tokio::task::spawn_blocking(move || -> Result<_, StatusCode> {
                let _permit = permit;
                let (processed, content_type) = process_image_blocking(data, params, path)?;
                Ok(CachedImage::new(Bytes::from(processed), content_type))
            })
            .await
            .map_err(|_| {
                tracing::error!("Image processing task panicked");
                StatusCode::INTERNAL_SERVER_ERROR
            })??;
            write_disk_cache(cache_key, &cached).await;
            Ok(cached)
        })
        .await
        .map_err(|status| *status)
}

/// 图片访问与动态处理的 Axum handler。
///
/// 路径/参数校验后：无参数原图直返（限流）；处理路径先查内存/磁盘缓存（命中不计费，
/// 避免单页大量缩略图触发 429 误杀），miss 时扣限流令牌并按 key 合并并发生成。
pub async fn serve_image(
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(path): Path<String>,
    Query(params): Query<ImageParams>,
    headers: HeaderMap,
) -> Response {
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr);
    let request_ip = || crate::api::rate_limit::get_client_ip_with_peer(&headers, peer);

    if !is_path_safe(&path).await {
        return StatusCode::FORBIDDEN.into_response();
    }

    let file_path = format!("uploads/{}", path);

    // Validate params
    if let Err(status) = params.validate() {
        return status.into_response();
    }

    // No processing params: return raw file with long-lived cache headers.
    if params.is_empty() {
        // 原图直返不经过任何缓存层（每次真实读盘），保留限流防带宽滥用。
        if let Err(resp) = crate::api::rate_limit::check_image_limit(&request_ip().await) {
            return *resp;
        }
        // 原始分支也限制大小，避免读取超大文件撑爆内存（M3）；至少 20 MiB，
        // 并自动覆盖当前配置的上传单图上限，防止调大上限后原图直返被 413 拒。
        const MIN_RAW_BYTES: u64 = 20 * 1024 * 1024;
        let max_raw_bytes = MIN_RAW_BYTES.max(
            crate::api::settings::runtime_upload_settings()
                .await
                .max_file_size_bytes() as u64,
        );
        return match tokio::fs::metadata(&file_path).await {
            Ok(meta) if meta.len() > max_raw_bytes => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Ok(_) => match tokio::fs::read(&file_path).await {
                Ok(data) => {
                    let ct = content_type(detect_format(&path));
                    CachedImage::new(Bytes::from(data), ct)
                        .response("public, max-age=31536000, immutable", &headers)
                }
                Err(_) => StatusCode::NOT_FOUND.into_response(),
            },
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        };
    }

    let cache_key = params.cache_key(&path);
    const PROCESSED_CACHE_CONTROL: &str = "public, max-age=86400";
    if let Some(cached) = IMAGE_CACHE.get(&cache_key).await {
        return cached.response(PROCESSED_CACHE_CONTROL, &headers);
    }

    // 磁盘缓存无法按路径前缀失效：查磁盘缓存前先确认原图仍在磁盘上，
    // 防止已删除素材被旧的 `uploads/.cache/` 条目复活。
    let source_exists = matches!(tokio::fs::try_exists(&file_path).await, Ok(true));
    if source_exists {
        if let Some(cached) = read_disk_cache(&cache_key).await {
            IMAGE_CACHE.insert(cache_key, cached.clone()).await;
            return cached.response(PROCESSED_CACHE_CONTROL, &headers);
        }
    }

    // 两层缓存均未命中的每个请求按各自 IP 计费；只合并后续生成，不共享限流错误。
    if let Err(resp) = crate::api::rate_limit::check_image_limit(&request_ip().await) {
        return *resp;
    }
    if !source_exists {
        return StatusCode::NOT_FOUND.into_response();
    }

    match load_processed_image(&IMAGE_CACHE, &cache_key, path, params).await {
        Ok(cached) => cached.response(PROCESSED_CACHE_CONTROL, &headers),
        Err(status) => status.into_response(),
    }
}

/// 图片尺寸缓存（moka sync）。key = 相对路径如 "2026/06/22/x.webp"。
/// 用 sync cache 而非 future cache：render_markdown_enhanced 是同步函数，不能 .await。
static IMAGE_DIMENSIONS_CACHE: LazyLock<SyncCache<String, (u32, u32)>> = LazyLock::new(|| {
    let ttl =
        std::time::Duration::from_secs(crate::config::image_limit().dimensions_cache_ttl_secs);
    SyncCache::builder()
        .max_capacity(4096)
        .time_to_live(ttl)
        .build()
});

/// 同步校验 `rel_path` 严格落在 `uploads/` 目录内（防 `..`、绝对路径、NUL 与符号链接逃逸）。
fn safe_uploads_path_sync(rel_path: &str) -> Option<std::path::PathBuf> {
    if rel_path.is_empty()
        || rel_path.contains('\0')
        || rel_path.contains("..")
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
        || rel_path == ".cache"
        || rel_path.starts_with(".cache/")
    {
        return None;
    }
    let uploads_root = std::fs::canonicalize("uploads").ok()?;
    let full = std::fs::canonicalize(uploads_root.join(rel_path)).ok()?;
    full.starts_with(&uploads_root).then_some(full)
}

/// 读取图片真实尺寸（只读 header，不解码像素）。
///
/// - `rel_path`：相对路径如 "2026/06/22/x.webp"（不含 /uploads/ 前缀和 query）
/// - 优先查缓存；miss 时先校验路径位于 `uploads/` 内，再读文件头解析尺寸并写入缓存
/// - 失败返回 None（调用方回退到不设 aspect-ratio）
pub fn get_image_dimensions(rel_path: &str) -> Option<(u32, u32)> {
    if rel_path.is_empty()
        || rel_path.contains('\0')
        || rel_path.contains("..")
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
    {
        return None;
    }
    if let Some(dims) = IMAGE_DIMENSIONS_CACHE.get(rel_path) {
        return Some(dims);
    }
    let full_path = safe_uploads_path_sync(rel_path)?;
    // 只读取文件头部：尺寸信息位于各格式 header（PNG IHDR / GIF / WebP RIFF /
    // JPEG SOF），无需把整张多 MB 图片读进内存。JPEG 的 SOF 可能跟在
    // EXIF/APPn 标记之后，64 KiB 足以覆盖常见情况。
    let file = std::fs::File::open(&full_path).ok()?;
    use std::io::Read;
    let mut header = Vec::new();
    file.take(65_536).read_to_end(&mut header).ok()?;
    let dims = read_dimensions_from_bytes(&header, rel_path)?;
    IMAGE_DIMENSIONS_CACHE.insert(rel_path.to_string(), dims);
    Some(dims)
}

/// 按扩展名分发：webp 走 zenwebp header，gif/png/jpeg 走 image crate。
fn read_dimensions_from_bytes(data: &[u8], path: &str) -> Option<(u32, u32)> {
    let ext = std::path::Path::new(path)
        .extension()?
        .to_str()?
        .to_lowercase();
    match ext.as_str() {
        "webp" => read_webp_dimensions(data),
        "jpg" | "jpeg" => read_image_dimensions(data, image::ImageFormat::Jpeg),
        "png" => read_image_dimensions(data, image::ImageFormat::Png),
        "gif" => read_image_dimensions(data, image::ImageFormat::Gif),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat as Fmt;

    fn params_with(f: impl FnOnce(&mut ImageParams)) -> ImageParams {
        let mut p = ImageParams::default();
        f(&mut p);
        p
    }

    fn encode_image(w: u32, h: u32, format: Fmt) -> Vec<u8> {
        let img = image::DynamicImage::new_rgb8(w, h);
        if format == Fmt::WebP {
            return crate::infra::webp::encode(&img, 85.0, 2).unwrap();
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, format).unwrap();
        buf.into_inner()
    }

    fn synth_vp8_riff(w: u16, h: u16) -> Vec<u8> {
        let mut buf = b"RIFF\x00\x00\x00\x00WEBPVP8 \x00\x00\x00\x00".to_vec();
        buf.extend_from_slice(&[0x00, 0x00, 0x00, 0x9d, 0x01, 0x2a]);
        buf.extend_from_slice(&w.to_le_bytes());
        buf.extend_from_slice(&h.to_le_bytes());
        buf
    }

    fn synth_vp8l_riff(w: u32, h: u32) -> Vec<u8> {
        let mut buf = b"RIFF\x00\x00\x00\x00WEBPVP8L\x00\x00\x00\x00".to_vec();
        buf.push(0x2f);
        buf.extend_from_slice(&((w - 1) | ((h - 1) << 14)).to_le_bytes());
        buf.resize(30, 0);
        buf
    }

    fn synth_vp8x_riff(w: u32, h: u32) -> Vec<u8> {
        let mut buf = b"RIFF\x00\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00".to_vec();
        buf.extend_from_slice(&[0, 0, 0, 0]);
        let (wm1, hm1) = (w - 1, h - 1);
        buf.extend_from_slice(&[wm1 as u8, (wm1 >> 8) as u8, (wm1 >> 16) as u8]);
        buf.extend_from_slice(&[hm1 as u8, (hm1 >> 8) as u8, (hm1 >> 16) as u8]);
        buf
    }

    #[test]
    fn read_dimensions_cases() {
        let mut bad_sig = synth_vp8x_riff(100, 100);
        bad_sig[0] = b'X';
        for (case, data, expected) in [
            ("vp8", synth_vp8_riff(640, 480), Some((640, 480))),
            ("vp8l", synth_vp8l_riff(100, 50), Some((100, 50))),
            (
                "vp8l_max",
                synth_vp8l_riff(16384, 16384),
                Some((16384, 16384)),
            ),
            (
                "vp8l_25bytes",
                synth_vp8l_riff(100, 50)[..25].to_vec(),
                Some((100, 50)),
            ),
            ("vp8x", synth_vp8x_riff(1920, 1080), Some((1920, 1080))),
            ("bad_sig", bad_sig, None),
            ("short", b"RIFF\x00\x00\x00\x00WEBP".to_vec(), None),
            ("zero", synth_vp8_riff(0, 100), None),
        ] {
            assert_eq!(read_webp_dimensions(&data), expected, "case: {case}");
        }

        let webp = encode_image(16, 9, Fmt::WebP);
        let png = encode_image(32, 24, Fmt::Png);
        assert_eq!(read_dimensions_from_bytes(&webp, "t.webp"), Some((16, 9)));
        assert_eq!(read_dimensions_from_bytes(&png, "t.png"), Some((32, 24)));
        assert_eq!(read_dimensions_from_bytes(b"not an image", "t.xyz"), None);
        assert_eq!(read_dimensions_by_mime(&webp, "image/webp"), Ok((16, 9)));
    }

    /// 大于 64 KiB 的 VP8X WebP 截断到 64 KiB 前缀后仍能解析尺寸。
    #[test]
    fn read_webp_vp8x_large_truncated() {
        let (w, h) = (400, 400);
        let mut rgba = image::RgbaImage::new(w, h);
        let mut s: u64 = 42;
        for px in rgba.iter_mut() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            *px = (s >> 33) as u8;
        }
        let webp =
            crate::infra::webp::encode(&image::DynamicImage::ImageRgba8(rgba), 100.0, 0).unwrap();
        assert!(webp.len() > 65_536, "expected > 64 KiB, got {}", webp.len());
        assert_eq!(read_webp_dimensions(&webp[..65_536]), Some((w, h)));
    }

    fn patterned_bytes(format: Fmt) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 32, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 7) as u8, (x * y) as u8])
        }));
        if format == Fmt::WebP {
            return crate::infra::webp::encode(&img, 95.0, 2).unwrap();
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        if format == Fmt::Jpeg {
            img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut buf, 95,
            ))
            .unwrap();
        } else {
            img.write_to(&mut buf, format).unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn process_image_blocking_preserves_size_only_noop() {
        for (format, ext) in [(Fmt::Png, "png"), (Fmt::Jpeg, "jpeg"), (Fmt::WebP, "webp")] {
            let data = patterned_bytes(format);
            for (w, h) in [
                (Some(64), None),
                (Some(128), None),
                (None, Some(32)),
                (None, Some(64)),
                (Some(64), Some(32)),
                (Some(128), Some(64)),
            ] {
                let params = params_with(|p| (p.w, p.h) = (w, h));
                let (output, ct) =
                    process_image_blocking(data.clone(), params, format!("test.{ext}")).unwrap();
                assert_eq!(output, data, "{ext}, w={w:?}, h={h:?}");
                assert_eq!(ct, content_type(format));
            }
        }
    }

    #[test]
    fn process_image_blocking_honors_requested_transforms() {
        let run = |data, p, name: &str| process_image_blocking(data, p, name.into()).unwrap();
        let png = patterned_bytes(Fmt::Png);

        for (p, exp_fmt, exp_dims) in [
            (params_with(|p| p.w = Some(32)), Fmt::Png, (32, 16)),
            (params_with(|p| p.h = Some(16)), Fmt::Png, (32, 16)),
            (
                params_with(|p| (p.w, p.format) = (Some(64), Some("jpeg".into()))),
                Fmt::Jpeg,
                (64, 32),
            ),
            (
                params_with(|p| (p.w, p.rotate) = (Some(64), Some(90))),
                Fmt::Png,
                (32, 64),
            ),
        ] {
            let (out, ct) = run(png.clone(), p, "test.png");
            assert_eq!(ct, content_type(exp_fmt));
            assert_eq!(read_image_dimensions(&out, exp_fmt), Some(exp_dims));
        }

        let (out, ct) = run(
            encode_image(100, 100, Fmt::Png),
            params_with(|p| (p.w, p.format) = (Some(50), Some("webp".into()))),
            "test.png",
        );
        assert!(!out.is_empty() && ct == "image/webp");

        let jpeg = patterned_bytes(Fmt::Jpeg);
        let (out, ct) = run(
            jpeg.clone(),
            params_with(|p| (p.w, p.quality) = (Some(64), Some(10))),
            "test.jpeg",
        );
        assert_ne!(out, jpeg);
        assert_eq!(ct, content_type(Fmt::Jpeg));

        for p in [
            params_with(|p| (p.w, p.rotate) = (Some(64), Some(0))),
            params_with(|p| (p.w, p.format) = (Some(64), Some("png".into()))),
            params_with(|p| (p.w, p.thumb) = (Some(64), Some("64x32".into()))),
        ] {
            assert!(!p.is_resize_noop(64, 32));
        }

        // 截断的 WebP 即使 header 尺寸满足 noop，也必须因解码失败返回 422。
        let mut truncated = patterned_bytes(Fmt::WebP);
        truncated.truncate(30);
        assert_eq!(read_webp_dimensions(&truncated), Some((64, 32)));
        assert_eq!(
            process_image_blocking(truncated, params_with(|p| p.w = Some(64)), "t.webp".into()),
            Err(StatusCode::UNPROCESSABLE_ENTITY)
        );
    }

    #[test]
    fn upload_dimensions_cases() {
        let max_d = *MAX_IMAGE_DIMENSION;
        let cases = [
            (
                "small_png",
                encode_image(100, 100, Fmt::Png),
                "image/png",
                Ok(()),
            ),
            // 7000×7000 ≈ 49M 像素，单边与总像素均在默认上限内。
            (
                "boundary",
                encode_image(7000, 7000, Fmt::Png),
                "image/png",
                Ok(()),
            ),
            (
                "over_w",
                encode_image(max_d + 1, 1, Fmt::Png),
                "image/png",
                Err("尺寸过大"),
            ),
            (
                "over_h",
                encode_image(1, max_d + 1, Fmt::Png),
                "image/png",
                Err("尺寸过大"),
            ),
            (
                "webp",
                encode_image(64, 48, Fmt::WebP),
                "image/webp",
                Ok(()),
            ),
            ("gif", encode_image(32, 32, Fmt::Gif), "image/gif", Ok(())),
            (
                "corrupt",
                b"not an image at all".to_vec(),
                "image/png",
                Err("图片文件损坏或格式不正确"),
            ),
        ];
        for (case, data, mime, expected) in cases {
            let res = upload_dimensions(&data, mime);
            match expected {
                Ok(()) => assert!(res.is_ok(), "case {case} should succeed, got {res:?}"),
                Err(sub) => {
                    let Err(err) = res else {
                        panic!("case {case} should fail");
                    };
                    assert!(
                        err.contains(sub),
                        "case {case}: expected {sub:?} in {err:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn image_params_validate_cases() {
        assert!(ImageParams::default().validate().is_ok());
        for (w, ok) in [(100, true), (0, false), (*MAX_IMAGE_DIMENSION + 1, false)] {
            assert_eq!(
                params_with(|p| p.w = Some(w)).validate().is_ok(),
                ok,
                "w={w}"
            );
        }
        for (angle, ok) in [(0, true), (90, true), (180, true), (270, true), (45, false)] {
            assert_eq!(
                params_with(|p| p.rotate = Some(angle)).validate().is_ok(),
                ok,
                "rot={angle}"
            );
        }
        for (fmt, ok) in [
            ("jpeg", true),
            ("jpg", true),
            ("png", true),
            ("webp", true),
            ("JPEG", true),
            ("PNG", true),
            ("gif", false),
        ] {
            assert_eq!(
                params_with(|p| p.format = Some(fmt.into()))
                    .validate()
                    .is_ok(),
                ok,
                "fmt={fmt}"
            );
        }
        for (thumb, ok) in [("200x150", true), ("200", false)] {
            assert_eq!(
                params_with(|p| p.thumb = Some(thumb.into()))
                    .validate()
                    .is_ok(),
                ok,
                "thumb={thumb}"
            );
        }
        for (q, ok) in [(85, true), (0, false), (101, false)] {
            assert_eq!(
                params_with(|p| p.quality = Some(q)).validate().is_ok(),
                ok,
                "q={q}"
            );
        }
    }

    #[tokio::test]
    async fn is_path_safe_cases() {
        for (path, expected) in [
            ("images/photo.jpg", true),
            ("2024/01/photo.png", true),
            ("../etc/passwd", false),
            ("foo/../../bar", false),
            ("foo\0bar", false),
            ("/etc/passwd", false),
            (".cache", false),
            (".cache/cache_deadbeef.dat", false),
            ("a\\b.png", false),
        ] {
            assert_eq!(is_path_safe(path).await, expected, "path: {path:?}");
        }
    }

    #[test]
    fn detect_format_and_cache_key_cases() {
        for (path, expected) in [
            ("photo.jpg", Fmt::Jpeg),
            ("photo.jpeg", Fmt::Jpeg),
            ("PHOTO.JPG", Fmt::Jpeg),
            ("icon.png", Fmt::Png),
            ("anim.webp", Fmt::WebP),
            ("file.xyz", Fmt::Jpeg),
        ] {
            assert_eq!(detect_format(path), expected, "path: {path}");
        }

        let (p1, p2) = (
            params_with(|p| p.w = Some(100)),
            params_with(|p| p.w = Some(200)),
        );
        assert_ne!(p1.cache_key("img.jpg"), p2.cache_key("img.jpg"));
        assert!(ImageParams::default().is_empty() && !p1.is_empty());

        let base = disk_cache_base("path|w=800");
        assert_eq!(base, disk_cache_base("path|w=800"));
        assert!(base.starts_with("uploads/.cache/cache_"));
        assert_ne!(base, disk_cache_base("path|w=1200"));
    }

    #[test]
    fn image_response_and_etag_cases() {
        let data = Bytes::from_static(&[1, 2, 3]);
        let webp = HeaderValue::from_static("image/webp");
        let image = CachedImage::new(data.clone(), webp);
        let ok = image
            .clone()
            .response("public, max-age=86400", &HeaderMap::new());
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_TYPE], "image/webp");
        assert_eq!(ok.headers()[header::CACHE_CONTROL], "public, max-age=86400");
        let etag = "\"039058c6f2c0cb492c533b0a4d14ef77\"";
        assert_eq!(ok.headers()[header::ETAG], etag);

        let mut req_headers = HeaderMap::new();
        for value in [etag.to_owned(), format!("\"old\", W/{etag}"), "*".into()] {
            req_headers.insert(
                header::IF_NONE_MATCH,
                HeaderValue::from_str(&value).unwrap(),
            );
            let not_mod = image
                .clone()
                .response("public, max-age=86400", &req_headers);
            assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(not_mod.headers()[header::ETAG], etag);
            assert_eq!(not_mod.headers()[header::CONTENT_TYPE], "image/webp");
            assert_eq!(
                not_mod.headers()[header::CACHE_CONTROL],
                "public, max-age=86400"
            );
            assert_eq!(not_mod.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        }
        req_headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"old\""));
        assert_eq!(
            image
                .response("public, max-age=86400", &req_headers)
                .status(),
            StatusCode::OK
        );

        let raw = CachedImage::new(data, HeaderValue::from_static("image/jpeg"))
            .response("public, max-age=31536000, immutable", &HeaderMap::new());
        assert_eq!(raw.status(), StatusCode::OK);
        assert!(raw.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable"));
    }

    /// 每个测试用独立的 TEST-NET-3 地址：governor 按 IP 分桶，互不影响，无需 serial。
    fn unique_peer(third: u8) -> SocketAddr {
        SocketAddr::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, third)),
            8080,
        )
    }

    async fn call_serve(peer: SocketAddr, path: &str, params: ImageParams) -> Response {
        serve_image(
            Some(Extension(ConnectInfo(peer))),
            Path(path.to_string()),
            Query(params),
            HeaderMap::new(),
        )
        .await
    }

    #[tokio::test]
    async fn serve_image_cache_hit_does_not_consume_rate_limit_tokens() {
        let path = "test/rl_hit.webp";
        let params = params_with(|p| p.thumb = Some("300x300".into()));
        let key = params.cache_key(path);
        IMAGE_CACHE
            .insert(
                key.clone(),
                CachedImage::new(
                    Bytes::from_static(b"cached"),
                    HeaderValue::from_static("image/webp"),
                ),
            )
            .await;

        let peer = unique_peer(1);
        for _ in 0..60 {
            let resp = call_serve(peer, path, params.clone()).await;
            assert_eq!(resp.status(), StatusCode::OK, "缓存命中不应消耗限流令牌");
        }
        IMAGE_CACHE.invalidate(&key).await;
    }

    #[tokio::test]
    async fn serve_image_cache_miss_is_rate_limited_with_retry_after() {
        let peer = unique_peer(2);
        let (mut not_found, mut too_many) = (0, 0);
        for w in 1..=60_u32 {
            let resp = call_serve(
                peer,
                "test/rl_miss_nonexistent.webp",
                params_with(|p| p.w = Some(w)),
            )
            .await;
            match resp.status() {
                StatusCode::NOT_FOUND => not_found += 1,
                StatusCode::TOO_MANY_REQUESTS => {
                    too_many += 1;
                    let retry_after = resp.headers()[header::RETRY_AFTER].to_str().unwrap();
                    assert!(retry_after.parse::<u64>().unwrap() >= 1);
                }
                other => panic!("unexpected status {other}"),
            }
        }
        assert!(not_found > 0 && too_many > 0);
    }

    struct TestImage {
        directory: std::path::PathBuf,
        path: String,
        params: ImageParams,
        key: String,
    }

    impl TestImage {
        fn new(data: &[u8]) -> Self {
            let directory =
                std::path::PathBuf::from("uploads/test").join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("image.png"), data).unwrap();
            let path = format!(
                "test/{}/image.png",
                directory.file_name().unwrap().to_str().unwrap()
            );
            let params = params_with(|p| p.w = Some(32));
            let key = params.cache_key(&path);
            Self {
                directory,
                path,
                params,
                key,
            }
        }

        fn replace(&self, data: &[u8]) {
            std::fs::write(self.directory.join("image.png"), data).unwrap();
        }

        fn load<'a>(
            &'a self,
            cache: &'a Cache<String, CachedImage>,
        ) -> impl std::future::Future<Output = Result<CachedImage, StatusCode>> + 'a {
            load_processed_image(cache, &self.key, self.path.clone(), self.params.clone())
        }
    }

    impl Drop for TestImage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
            let base = disk_cache_base(&self.key);
            for suffix in [".dat", ".ct", ".dat.tmp", ".ct.tmp"] {
                let _ = std::fs::remove_file(format!("{base}{suffix}"));
            }
        }
    }

    async fn hold_image_permits() -> tokio::sync::SemaphorePermit<'static> {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(2);
        IMAGE_PROCESSING_PERMITS
            .acquire_many(cores.clamp(2, 8) as u32)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn processed_image_concurrent_requests_share_bytes() {
        let file = TestImage::new(&patterned_bytes(Fmt::Png));
        let cache = Cache::new(1);
        let permits = hold_image_permits().await;
        let mut requests: Vec<_> = (0..16).map(|_| Box::pin(file.load(&cache))).collect();
        for request in &mut requests {
            assert!(futures::poll!(request.as_mut()).is_pending());
        }
        drop(permits);
        let results = futures::future::join_all(requests).await;
        let first = results[0].as_ref().unwrap();
        assert_eq!(read_image_dimensions(&first.data, Fmt::Png), Some((32, 16)));
        let first_ptr = first.data.as_ptr();
        for result in results {
            let image = result.unwrap();
            assert_eq!(image.content_type, content_type(Fmt::Png));
            assert_eq!(image.data.as_ptr(), first_ptr);
        }
    }

    #[tokio::test]
    async fn processed_image_failed_build_can_recover() {
        let file = TestImage::new(b"broken");
        let cache = Cache::new(1);
        let permits = hold_image_permits().await;
        let mut requests: Vec<_> = (0..16).map(|_| Box::pin(file.load(&cache))).collect();
        for request in &mut requests {
            assert!(futures::poll!(request.as_mut()).is_pending());
        }
        drop(permits);
        for result in futures::future::join_all(requests).await {
            assert_eq!(result.unwrap_err(), StatusCode::UNPROCESSABLE_ENTITY);
        }
        file.replace(&patterned_bytes(Fmt::Png));
        let image = file.load(&cache).await.unwrap();
        assert_eq!(read_image_dimensions(&image.data, Fmt::Png), Some((32, 16)));
    }

    #[tokio::test]
    async fn processed_image_cancelled_initializer_releases_waiter() {
        let file = TestImage::new(&patterned_bytes(Fmt::Png));
        let cache = Cache::new(1);
        let permits = hold_image_permits().await;
        let mut leader = Box::pin(file.load(&cache));
        let mut waiter = Box::pin(file.load(&cache));
        assert!(futures::poll!(leader.as_mut()).is_pending());
        assert!(futures::poll!(waiter.as_mut()).is_pending());
        drop(leader);
        drop(permits);
        let image = tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read_image_dimensions(&image.data, Fmt::Png), Some((32, 16)));
    }

    #[tokio::test]
    async fn serve_image_rate_limit_isolated_between_peers() {
        let file = TestImage::new(&patterned_bytes(Fmt::Png));
        let peer = unique_peer(3);
        let ip =
            crate::api::rate_limit::get_client_ip_with_peer(&HeaderMap::new(), Some(peer)).await;
        while crate::api::rate_limit::check_image_limit(&ip).is_ok() {}
        let limited = call_serve(peer, &file.path, file.params.clone()).await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(limited.headers().contains_key(header::RETRY_AFTER));
        let response = call_serve(unique_peer(4), &file.path, file.params.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        let data = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(read_image_dimensions(&data, Fmt::Png), Some((32, 16)));
        IMAGE_CACHE.invalidate(&file.key).await;
    }

    fn make_animated_webp() -> Vec<u8> {
        use zenwebp::mux::{AnimationConfig, AnimationEncoder};
        use zenwebp::{EncoderConfig, PixelLayout};

        let mut enc = AnimationEncoder::new(8, 8, AnimationConfig::default()).unwrap();
        let cfg = EncoderConfig::new_lossy();
        enc.add_frame(&[255u8; 8 * 8 * 3], PixelLayout::Rgb8, 0, &cfg)
            .unwrap();
        enc.add_frame(&[0u8; 8 * 8 * 3], PixelLayout::Rgb8, 100, &cfg)
            .unwrap();
        enc.finalize(100).unwrap()
    }

    #[test]
    fn is_animated_image_and_passthrough_cases() {
        let animated_webp = make_animated_webp();
        assert!(
            zenwebp::detect::probe(&animated_webp)
                .unwrap()
                .has_animation
        );

        let mut anim_gif = b"GIF89a".to_vec();
        anim_gif.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00\x3b");

        let cases: [(&str, Vec<u8>, Fmt, bool); 7] = [
            ("anim_webp", animated_webp.clone(), Fmt::WebP, true),
            (
                "static_webp",
                encode_image(32, 32, Fmt::WebP),
                Fmt::WebP,
                false,
            ),
            ("vp8x", synth_vp8x_riff(100, 100), Fmt::WebP, false),
            ("anim_gif", anim_gif, Fmt::Gif, true),
            (
                "static_gif",
                b"GIF89a\x01\x00\x01\x00".to_vec(),
                Fmt::Gif,
                false,
            ),
            ("jpeg", vec![0xFF, 0xD8, 0xFF], Fmt::Jpeg, false),
            ("png", vec![0x89, 0x50, 0x4E, 0x47], Fmt::Png, false),
        ];
        for (case, bytes, fmt, expected) in cases {
            assert_eq!(is_animated_image(&bytes, fmt), expected, "case: {case}");
        }

        let (out, ct) = process_image_blocking(
            animated_webp.clone(),
            params_with(|p| p.thumb = Some("300x300".into())),
            "2026/08/13/anim.webp".into(),
        )
        .unwrap();
        assert_eq!(out, animated_webp);
        assert_eq!(ct, "image/webp");

        let static_webp = encode_image(200, 200, Fmt::WebP);
        let (out, ct) = process_image_blocking(
            static_webp.clone(),
            params_with(|p| p.thumb = Some("50x50".into())),
            "static.webp".into(),
        )
        .unwrap();
        assert_ne!(out, static_webp);
        assert_eq!(ct, "image/webp");
    }

    #[test]
    fn get_image_dimensions_rejects_traversal_and_absolute_paths() {
        let tmp = std::env::temp_dir().join(format!("ygg_dim_guard_{}.png", std::process::id()));
        image::RgbaImage::new(3, 5).save(&tmp).unwrap();
        let abs = tmp.to_str().unwrap();
        assert_eq!(get_image_dimensions(abs), None);
        assert_eq!(get_image_dimensions("../Cargo.toml"), None);
        assert_eq!(get_image_dimensions(".cache/x.webp"), None);
        let _ = std::fs::remove_file(&tmp);
    }
}
