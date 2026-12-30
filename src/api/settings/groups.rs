//! 标准键值配置组：孤儿素材清理、上传并发、WebP、图片尺寸限制、SSR 页面缓存、
//! 图片磁盘缓存与限流配置。

use crate::api::error::ApiError;
use crate::models::settings::{
    AssetPurgeSettings, ImageCacheSettings, ImageLimitSettings, RateLimitSettings,
    SsrCacheSettings, TrashSettings, UploadSettings, WebpSettings,
};

use crate::api::error::AppError;
use crate::db::pool::get_conn;
use crate::models::settings as m;

macro_rules! read_opt_clamped {
    ($values:expr, $key:literal, $default:expr,) => {
        super::read_parsed($values, $key, $default)
    };
    ($values:expr, $key:literal, $default:expr, $clamp:path) => {
        super::read_clamped($values, $key, $default, $clamp)
    };
}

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
    (@seed ; $fields:tt) => {};
    (@seed $seed_fn:ident ; [
        $( ( $field:ident : $fty:ident, db: $db_key:literal, env: $env_key:literal, default: $default:expr, expected: $expected:literal $(, clamp: $clamp:path )? ) ),+ $(,)?
    ]) => {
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
    };
    (@save $ty:ident ; ; $fields:tt) => {};
    (@save $ty:ident ; $save_fn:ident ; [
        $( ( $field:ident : $fty:ident, db: $db_key:literal, $( env: $env_key:literal, )? default: $default:expr $(, expected: $expected:literal )? $(, clamp: $clamp:path )? ) ),+ $(,)?
    ]) => {
        pub(crate) async fn $save_fn(
            client: &tokio_postgres::Client,
            settings: $ty,
        ) -> Result<$ty, AppError> {
            let $ty { $( $field ),+ } = settings;
            $( $( let $field = $clamp($field); )? )+
            super::upsert_settings(client, &[$( ($db_key, $field.to_string()) ),+]).await?;
            Ok($ty { $( $field ),+ })
        }
    };
    (
        type: $ty:ident,
        log: $log_label:literal,
        $( seed: $seed_fn:ident, )?
        load: $load_fn:ident,
        $( save: $save_fn:ident, )?
        update: $update_request:ident,
        $( after_write: $after_write:path, )?
        fields: [
            $(
                (
                    $field:ident : $fty:ident,
                    db: $db_key:literal,
                    $( env: $env_key:literal, )?
                    default: $default:expr
                    $(, expected: $expected:literal )?
                    $(, clamp: $clamp:path )?
                )
            ),+ $(,)?
        ]
    ) => {
        define_settings_group!(@seed $( $seed_fn )? ; [
            $( ( $field : $fty, db: $db_key, $( env: $env_key, )? default: $default $(, expected: $expected )? $(, clamp: $clamp )? ) ),+
        ]);

        define_settings_group!(@save $ty ; $( $save_fn )? ; [
            $( ( $field : $fty, db: $db_key, $( env: $env_key, )? default: $default $(, expected: $expected )? $(, clamp: $clamp )? ) ),+
        ]);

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

        pub(crate) async fn $update_request(
            headers: Option<&http::HeaderMap>,
            settings: $ty,
        ) -> Result<$ty, ApiError> {
            let _user = crate::api::auth::admin_user_request(headers).await?;
            let $ty { $( $field ),+ } = settings;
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
    };
}

define_settings_group! {
    type: TrashSettings,
    log: "Trash settings updated",
    load: load_trash_settings,
    save: save_trash_settings,
    update: update_trash_settings_request,
    fields: [
        (auto_purge_enabled: bool, db: "trash_auto_purge_enabled", default: m::DEFAULT_AUTO_PURGE_ENABLED),
        (retention_days: i32, db: "trash_retention_days", default: m::DEFAULT_RETENTION_DAYS, clamp: TrashSettings::clamp_retention),
    ]
}

define_settings_group! {
    type: AssetPurgeSettings,
    log: "Asset purge settings updated",
    seed: seed_asset_purge_settings_from_env,
    load: load_asset_purge_settings,
    update: update_asset_purge_settings_request,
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
    update: update_upload_settings_request,
    after_write: crate::tasks::cache_sync::sync_after_write,
    fields: [
        (concurrency: i32, db: "upload_concurrency", env: "UPLOAD_CONCURRENCY", default: m::DEFAULT_UPLOAD_CONCURRENCY, expected: "整数", clamp: UploadSettings::clamp_concurrency),
        (max_file_size_mb: u32, db: "upload_max_file_size_mb", env: "UPLOAD_MAX_FILE_SIZE_MB", default: m::DEFAULT_UPLOAD_MAX_FILE_SIZE_MB, expected: "正整数", clamp: UploadSettings::clamp_max_file_size_mb),
        (note_max_file_size_mb: u32, db: "note_upload_max_file_size_mb", env: "NOTE_UPLOAD_MAX_FILE_SIZE_MB", default: m::DEFAULT_NOTE_UPLOAD_MAX_FILE_SIZE_MB, expected: "正整数", clamp: UploadSettings::clamp_note_max_file_size_mb),
    ]
}

/// 运行时读取上传配置：先查 moka 缓存，未命中查 DB 并回填。
pub(crate) async fn runtime_upload_settings() -> UploadSettings {
    super::runtime_cached_settings(
        "上传",
        crate::cache::get_upload_settings,
        crate::cache::set_upload_settings,
        |client| Box::pin(load_upload_settings(client)),
    )
    .await
}

define_settings_group! {
    type: WebpSettings,
    log: "WebP settings updated (需重启生效)",
    seed: seed_webp_settings_from_env,
    load: load_webp_settings,
    update: update_webp_settings_request,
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
    update: update_image_limit_settings_request,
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
    update: update_ssr_cache_settings_request,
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
    update: update_image_cache_settings_request,
    after_write: crate::tasks::cache_sync::sync_after_write,
    fields: [
        (disk_cache_max_mb: u32, db: "image_disk_cache_max_mb", env: "IMAGE_DISK_CACHE_MAX_MB", default: m::DEFAULT_IMAGE_DISK_CACHE_MAX_MB, expected: "正整数", clamp: ImageCacheSettings::clamp_max_mb),
        (disk_cache_max_age_hours: u32, db: "image_disk_cache_max_age_hours", env: "IMAGE_DISK_CACHE_MAX_AGE_HOURS", default: m::DEFAULT_IMAGE_DISK_CACHE_MAX_AGE_HOURS, expected: "正整数", clamp: ImageCacheSettings::clamp_max_age_hours),
    ]
}

/// 运行时读取图片磁盘缓存配置：先查 moka 缓存，未命中查 DB 并回填。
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
    update: update_rate_limit_settings_request,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires DATABASE_URL; uses only a connection-local temporary table"]
    async fn trash_settings_database_roundtrip() {
        let url =
            std::env::var("DATABASE_URL").expect("set DATABASE_URL to run this database test");
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        let connection = tokio::spawn(connection);
        client
            .batch_execute(
                "CREATE TEMP TABLE settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
                )",
            )
            .await
            .unwrap();

        assert_eq!(
            load_trash_settings(&client).await.unwrap(),
            TrashSettings::default()
        );
        client
            .batch_execute(
                "INSERT INTO settings (key, value) VALUES
                    ('trash_auto_purge_enabled', 'invalid'),
                    ('trash_retention_days', 'invalid')",
            )
            .await
            .unwrap();
        assert_eq!(
            load_trash_settings(&client).await.unwrap(),
            TrashSettings::default()
        );

        for (enabled, input_days, expected_days) in [(true, -5, 1), (false, 366, 365), (true, 7, 7)]
        {
            let expected = TrashSettings {
                auto_purge_enabled: enabled,
                retention_days: expected_days,
            };
            assert_eq!(
                save_trash_settings(
                    &client,
                    TrashSettings {
                        auto_purge_enabled: enabled,
                        retention_days: input_days,
                    }
                )
                .await
                .unwrap(),
                expected
            );
            assert_eq!(load_trash_settings(&client).await.unwrap(), expected);
            let stored: String = client
                .query_one(
                    "SELECT value FROM settings WHERE key = 'trash_retention_days'",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            assert_eq!(stored, expected_days.to_string());
        }

        for (stored, expected_days) in [("-5", 1), ("366", 365)] {
            client
                .execute(
                    "UPDATE settings SET value = $1 WHERE key = 'trash_retention_days'",
                    &[&stored],
                )
                .await
                .unwrap();
            assert_eq!(
                load_trash_settings(&client).await.unwrap().retention_days,
                expected_days
            );
        }

        client
            .batch_execute("ALTER TABLE pg_temp.settings RENAME COLUMN value TO invalid_value")
            .await
            .unwrap();
        assert!(matches!(
            load_trash_settings(&client).await,
            Err(AppError::Query(_))
        ));
        assert!(matches!(
            save_trash_settings(
                &client,
                TrashSettings {
                    auto_purge_enabled: true,
                    retention_days: 30,
                }
            )
            .await,
            Err(AppError::Query(_))
        ));
        drop(client);
        connection.await.unwrap().unwrap();
    }
}
