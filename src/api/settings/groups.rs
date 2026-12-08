//! 标准键值配置组：孤儿素材清理、上传并发、WebP、图片尺寸限制、SSR 页面缓存、
//! 图片磁盘缓存与限流配置。

// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::{
    AssetPurgeSettings, ImageCacheSettings, ImageLimitSettings, RateLimitSettings,
    SsrCacheSettings, UploadSettings, WebpSettings,
};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::settings as m;

#[cfg(feature = "server")]
macro_rules! read_opt_clamped {
    ($values:expr, $key:literal, $default:expr,) => {
        super::read_parsed($values, $key, $default)
    };
    ($values:expr, $key:literal, $default:expr, $clamp:path) => {
        super::read_clamped($values, $key, $default, $clamp)
    };
}

#[cfg(feature = "server")]
macro_rules! push_env_opt_clamped {
    ($seeds:expr, $fty:ident, $env_key:literal, $db_key:literal, $expected:literal,) => {
        super::push_env_parsed::<$fty>(
            $seeds,
            $env_key,
            $db_key,
            std::convert::identity,
            $expected,
        );
    };
    ($seeds:expr, $fty:ident, $env_key:literal, $db_key:literal, $expected:literal, $clamp:path) => {
        super::push_env_parsed::<$fty>($seeds, $env_key, $db_key, $clamp, $expected);
    };
}

macro_rules! define_settings_group {
    (
        type: $ty:ident,
        log: $log_label:literal,
        seed: $seed_fn:ident,
        load: $load_fn:ident,
        get: ($get_struct:ident, $get_fn:ident, $get_ep:tt, $get_request:ident),
        update: ($update_struct:ident, $update_fn:ident, $update_ep:tt, $update_request:ident),
        $( cache_set: ($cache_gen:path, $cache_set:path), )?
        $( after_write: $after_write:path, )?
        fields: [
            $(
                (
                    $field:ident : $fty:ident,
                    db: $db_key:literal,
                    env: $env_key:literal,
                    default: $default:expr,
                    expected: $expected:literal
                    $(, clamp: $clamp:path )?
                )
            ),+ $(,)?
        ]
    ) => {
        #[cfg(feature = "server")]
        pub(crate) async fn $seed_fn(
            client: &tokio_postgres::Client,
        ) -> Result<(), AppError> {
            let mut seeds: Vec<(&'static str, String)> = Vec::new();
            $(
                push_env_opt_clamped!(
                    &mut seeds,
                    $fty,
                    $env_key,
                    $db_key,
                    $expected,
                    $( $clamp )?
                );
            )+
            super::insert_env_seeds(client, seeds).await
        }

        #[cfg(feature = "server")]
        pub(crate) async fn $load_fn(
            client: &tokio_postgres::Client,
        ) -> Result<$ty, AppError> {
            let values = super::load_setting_values(client, &[$( $db_key ),+]).await?;
            Ok($ty {
                $(
                    $field: read_opt_clamped!(&values, $db_key, $default, $( $clamp )?),
                )+
            })
        }

        admin_endpoint! {
            $get_struct, $get_ep, $get_request(headers);
            pub async fn $get_fn() -> Result<$ty, ApiError> {
                let _user = crate::api::auth::admin_user_request(headers).await?;
                let client = get_conn().await.map_err(AppError::db_conn)?;
                $( let cache_gen = $cache_gen(); )?
                let settings = $load_fn(&client).await?;
                $( $cache_set(cache_gen, settings.clone()).await; )?
                Ok(settings)
            }
        }

        admin_endpoint! {
            $update_struct, $update_ep, $update_request(headers);
            pub async fn $update_fn($( $field: $fty ),+) -> Result<$ty, ApiError> {
                let _user = crate::api::auth::admin_user_request(headers).await?;
                $(
                    $( let $field = $clamp($field); )?
                )+
                let client = get_conn().await.map_err(AppError::db_conn)?;
                super::upsert_settings(
                    &**client,
                    &[$( ($db_key, $field.to_string()) ),+],
                )
                .await?;
                $( $after_write(&client).await; )?
                let settings = $ty { $( $field ),+ };
                tracing::info!("{}: {:?}", $log_label, settings);
                Ok(settings)
            }
        }
    };
}

define_settings_group! {
    type: AssetPurgeSettings,
    log: "Asset purge settings updated",
    seed: seed_asset_purge_settings_from_env,
    load: load_asset_purge_settings,
    get: (GetAssetPurgeSettings, get_asset_purge_settings, "get_asset_purge_settings", get_asset_purge_settings_request),
    update: (UpdateAssetPurgeSettings, update_asset_purge_settings, "update_asset_purge_settings", update_asset_purge_settings_request),
    fields: [
        (auto_purge_enabled: bool, db: "asset_orphan_purge_enabled", env: "ASSET_ORPHAN_PURGE_ENABLED", default: m::DEFAULT_ASSET_ORPHAN_PURGE_ENABLED, expected: "true/false"),
        (retention_days: i32, db: "asset_orphan_retention_days", env: "ASSET_ORPHAN_RETENTION_DAYS", default: m::DEFAULT_ASSET_ORPHAN_RETENTION_DAYS, expected: "正整数", clamp: AssetPurgeSettings::clamp_retention),
    ]
}

define_settings_group! {
    type: UploadSettings,
    log: "Upload settings updated",
    seed: seed_upload_settings_from_env,
    load: load_upload_settings,
    get: (GetUploadSettings, get_upload_settings, "get_upload_settings", get_upload_settings_request),
    update: (UpdateUploadSettings, update_upload_settings, "update_upload_settings", update_upload_settings_request),
    fields: [
        (concurrency: i32, db: "upload_concurrency", env: "UPLOAD_CONCURRENCY", default: m::DEFAULT_UPLOAD_CONCURRENCY, expected: "整数", clamp: UploadSettings::clamp_concurrency),
    ]
}

define_settings_group! {
    type: WebpSettings,
    log: "WebP settings updated (需重启生效)",
    seed: seed_webp_settings_from_env,
    load: load_webp_settings,
    get: (GetWebpSettings, get_webp_settings, "get_webp_settings", get_webp_settings_request),
    update: (UpdateWebpSettings, update_webp_settings, "update_webp_settings", update_webp_settings_request),
    fields: [
        (quality: f32, db: "webp_quality", env: "WEBP_QUALITY", default: m::DEFAULT_WEBP_QUALITY, expected: "浮点数", clamp: WebpSettings::clamp_quality),
        (method: u32, db: "webp_method", env: "WEBP_METHOD", default: m::DEFAULT_WEBP_METHOD, expected: "非负整数", clamp: WebpSettings::clamp_method),
    ]
}

define_settings_group! {
    type: ImageLimitSettings,
    log: "Image limit settings updated (需重启生效)",
    seed: seed_image_limit_settings_from_env,
    load: load_image_limit_settings,
    get: (GetImageLimitSettings, get_image_limit_settings, "get_image_limit_settings", get_image_limit_settings_request),
    update: (UpdateImageLimitSettings, update_image_limit_settings, "update_image_limit_settings", update_image_limit_settings_request),
    fields: [
        (max_dimension: u32, db: "image_max_dimension", env: "MAX_IMAGE_DIMENSION", default: m::DEFAULT_IMAGE_MAX_DIMENSION, expected: "正整数", clamp: ImageLimitSettings::clamp_max_dimension),
        (max_pixels: u64, db: "image_max_pixels", env: "MAX_IMAGE_PIXELS", default: m::DEFAULT_IMAGE_MAX_PIXELS, expected: "正整数", clamp: ImageLimitSettings::clamp_max_pixels),
        (dimensions_cache_ttl_secs: u64, db: "image_dimensions_cache_ttl_secs", env: "IMAGE_DIMENSIONS_CACHE_TTL_SECS", default: m::DEFAULT_IMAGE_DIMENSIONS_CACHE_TTL_SECS, expected: "正整数", clamp: ImageLimitSettings::clamp_dimensions_cache_ttl_secs),
    ]
}

define_settings_group! {
    type: SsrCacheSettings,
    log: "SSR cache settings updated (需重启生效)",
    seed: seed_ssr_cache_settings_from_env,
    load: load_ssr_cache_settings,
    get: (GetSsrCacheSettings, get_ssr_cache_settings, "get_ssr_cache_settings", get_ssr_cache_settings_request),
    update: (UpdateSsrCacheSettings, update_ssr_cache_settings, "update_ssr_cache_settings", update_ssr_cache_settings_request),
    fields: [
        (max_page_bytes: u64, db: "ssr_cache_max_page_bytes", env: "SSR_CACHE_MAX_PAGE_BYTES", default: m::DEFAULT_SSR_CACHE_MAX_PAGE_BYTES, expected: "正整数", clamp: SsrCacheSettings::clamp_max_page_bytes),
        (edge_ttl_secs: u64, db: "ssr_cache_edge_ttl_secs", env: "SSR_CACHE_EDGE_TTL_SECS", default: 0, expected: "非负整数", clamp: SsrCacheSettings::clamp_edge_ttl_secs),
    ]
}

define_settings_group! {
    type: ImageCacheSettings,
    log: "Image cache settings updated",
    seed: seed_image_cache_settings_from_env,
    load: load_image_cache_settings,
    get: (GetImageCacheSettings, get_image_cache_settings, "get_image_cache_settings", get_image_cache_settings_request),
    update: (UpdateImageCacheSettings, update_image_cache_settings, "update_image_cache_settings", update_image_cache_settings_request),
    cache_set: (
        crate::cache::image_cache_settings_generation,
        crate::cache::set_image_cache_settings
    ),
    after_write: crate::tasks::cache_sync::sync_after_write,
    fields: [
        (disk_cache_max_mb: u32, db: "image_disk_cache_max_mb", env: "IMAGE_DISK_CACHE_MAX_MB", default: m::DEFAULT_IMAGE_DISK_CACHE_MAX_MB, expected: "正整数", clamp: ImageCacheSettings::clamp_max_mb),
        (disk_cache_max_age_hours: u32, db: "image_disk_cache_max_age_hours", env: "IMAGE_DISK_CACHE_MAX_AGE_HOURS", default: m::DEFAULT_IMAGE_DISK_CACHE_MAX_AGE_HOURS, expected: "正整数", clamp: ImageCacheSettings::clamp_max_age_hours),
    ]
}

/// 运行时读取图片磁盘缓存配置：先查 moka 缓存，未命中查 DB 并回填。
#[cfg(feature = "server")]
pub(crate) async fn runtime_image_cache_settings() -> ImageCacheSettings {
    super::runtime_cached_settings(
        "图片缓存",
        crate::cache::get_image_cache_settings,
        crate::cache::set_image_cache_settings,
        |client| Box::pin(load_image_cache_settings(client)),
    )
    .await
}

define_settings_group! {
    type: RateLimitSettings,
    log: "Rate limit settings updated (需重启生效)",
    seed: seed_rate_limit_from_env,
    load: load_rate_limit_settings,
    get: (GetRateLimitSettings, get_rate_limit_settings, "get_rate_limit_settings", get_rate_limit_settings_request),
    update: (UpdateRateLimitSettings, update_rate_limit_settings, "update_rate_limit_settings", update_rate_limit_settings_request),
    fields: [
        (strict_per_sec: u32, db: "ratelimit_strict_per_sec", env: "RATE_LIMIT_STRICT_PER_SEC", default: m::DEFAULT_RATE_LIMIT_STRICT_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (strict_burst: u32, db: "ratelimit_strict_burst", env: "RATE_LIMIT_STRICT_BURST", default: m::DEFAULT_RATE_LIMIT_STRICT_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (upload_per_sec: u32, db: "ratelimit_upload_per_sec", env: "RATE_LIMIT_UPLOAD_PER_SEC", default: m::DEFAULT_RATE_LIMIT_UPLOAD_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (upload_burst: u32, db: "ratelimit_upload_burst", env: "RATE_LIMIT_UPLOAD_BURST", default: m::DEFAULT_RATE_LIMIT_UPLOAD_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (image_per_sec: u32, db: "ratelimit_image_per_sec", env: "RATE_LIMIT_IMAGE_PER_SEC", default: m::DEFAULT_RATE_LIMIT_IMAGE_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (image_burst: u32, db: "ratelimit_image_burst", env: "RATE_LIMIT_IMAGE_BURST", default: m::DEFAULT_RATE_LIMIT_IMAGE_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (comment_per_sec: u32, db: "ratelimit_comment_per_sec", env: "RATE_LIMIT_COMMENT_PER_SEC", default: m::DEFAULT_RATE_LIMIT_COMMENT_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (comment_burst: u32, db: "ratelimit_comment_burst", env: "RATE_LIMIT_COMMENT_BURST", default: m::DEFAULT_RATE_LIMIT_COMMENT_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (comment_upload_per_sec: u32, db: "ratelimit_comment_upload_per_sec", env: "RATE_LIMIT_COMMENT_UPLOAD_PER_SEC", default: m::DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (comment_upload_burst: u32, db: "ratelimit_comment_upload_burst", env: "RATE_LIMIT_COMMENT_UPLOAD_BURST", default: m::DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (comment_upload_daily: u32, db: "ratelimit_comment_upload_daily", env: "RATE_LIMIT_COMMENT_UPLOAD_DAILY", default: m::DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_DAILY, expected: "正整数", clamp: RateLimitSettings::clamp_daily),
        (code_exec_per_sec: u32, db: "ratelimit_code_exec_per_sec", env: "RATE_LIMIT_CODE_EXEC_PER_SEC", default: m::DEFAULT_RATE_LIMIT_CODE_EXEC_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (code_exec_burst: u32, db: "ratelimit_code_exec_burst", env: "RATE_LIMIT_CODE_EXEC_BURST", default: m::DEFAULT_RATE_LIMIT_CODE_EXEC_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (code_exec_daily: u32, db: "ratelimit_code_exec_daily", env: "RATE_LIMIT_CODE_EXEC_DAILY", default: m::DEFAULT_RATE_LIMIT_CODE_EXEC_DAILY, expected: "正整数", clamp: RateLimitSettings::clamp_daily),
        (unknown_per_sec: u32, db: "ratelimit_unknown_per_sec", env: "RATE_LIMIT_UNKNOWN_PER_SEC", default: m::DEFAULT_RATE_LIMIT_UNKNOWN_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (unknown_burst: u32, db: "ratelimit_unknown_burst", env: "RATE_LIMIT_UNKNOWN_BURST", default: m::DEFAULT_RATE_LIMIT_UNKNOWN_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (mcp_per_sec: u32, db: "ratelimit_mcp_per_sec", env: "RATE_LIMIT_MCP_PER_SEC", default: m::DEFAULT_RATE_LIMIT_MCP_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (mcp_burst: u32, db: "ratelimit_mcp_burst", env: "RATE_LIMIT_MCP_BURST", default: m::DEFAULT_RATE_LIMIT_MCP_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (mcp_upload_per_sec: u32, db: "ratelimit_mcp_upload_per_sec", env: "RATE_LIMIT_MCP_UPLOAD_PER_SEC", default: m::DEFAULT_RATE_LIMIT_MCP_UPLOAD_PER_SEC, expected: "正整数", clamp: RateLimitSettings::clamp_per_sec),
        (mcp_upload_burst: u32, db: "ratelimit_mcp_upload_burst", env: "RATE_LIMIT_MCP_UPLOAD_BURST", default: m::DEFAULT_RATE_LIMIT_MCP_UPLOAD_BURST, expected: "正整数", clamp: RateLimitSettings::clamp_burst),
        (gc_interval_secs: u32, db: "ratelimit_gc_interval_secs", env: "RATE_LIMIT_GC_INTERVAL_SECS", default: m::DEFAULT_RATE_LIMIT_GC_INTERVAL_SECS, expected: "正整数", clamp: RateLimitSettings::clamp_gc_interval),
    ]
}
