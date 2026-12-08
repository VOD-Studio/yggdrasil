//! 回收站、自动备份、素材上传与站点配置接口。
//!
//! 通用读写、环境变量播种与缓存回退逻辑集中在根模块；标准键值配置组由 `groups`
//! 声明式定义，含自定义校验/调度/公开缓存/只读快照的子域拆分为独立模块。全部公开项经
//! 本模块 `pub use` 聚合，`crate::api::settings::*` 路径保持不变。

mod backup;
mod groups;
mod runner;
mod security;
mod site;
mod system;
mod trash;

#[cfg(feature = "server")]
pub(crate) use backup::{get_backup_settings_request, update_backup_settings_request};
#[cfg(feature = "server")]
pub(crate) use groups::{
    get_asset_purge_settings_request, get_image_cache_settings_request,
    get_image_limit_settings_request, get_rate_limit_settings_request,
    get_ssr_cache_settings_request, get_upload_settings_request, get_webp_settings_request,
    update_asset_purge_settings_request, update_image_cache_settings_request,
    update_image_limit_settings_request, update_rate_limit_settings_request,
    update_ssr_cache_settings_request, update_upload_settings_request,
    update_webp_settings_request,
};
#[cfg(feature = "server")]
pub(crate) use runner::{get_runner_settings_request, update_runner_settings_request};
#[cfg(feature = "server")]
pub(crate) use security::{get_security_settings_request, update_security_settings_request};
#[cfg(feature = "server")]
pub(crate) use site::update_site_settings_request;
#[cfg(feature = "server")]
pub(crate) use system::get_system_info_request;
#[cfg(feature = "server")]
pub(crate) use trash::{get_trash_settings_request, update_trash_settings_request};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use std::collections::HashMap;
#[cfg(feature = "server")]
use std::future::Future;
#[cfg(feature = "server")]
use std::pin::Pin;

/// 批量播种首次启动环境变量配置（单次往返，`ON CONFLICT DO NOTHING`）。
#[cfg(feature = "server")]
pub(crate) async fn insert_env_seeds(
    client: &tokio_postgres::Client,
    seeds: Vec<(&'static str, String)>,
) -> Result<(), AppError> {
    if seeds.is_empty() {
        return Ok(());
    }

    let keys: Vec<&str> = seeds.iter().map(|(key, _)| *key).collect();
    let values: Vec<&str> = seeds.iter().map(|(_, value)| value.as_str()).collect();
    client
        .execute(
            "INSERT INTO settings (key, value)
             SELECT * FROM UNNEST($1::text[], $2::text[])
             ON CONFLICT (key) DO NOTHING",
            &[&keys, &values],
        )
        .await
        .map_err(AppError::query)?;

    for (key, value) in seeds {
        tracing::info!("配置已从环境变量播种: {key}={value}（仅键缺失时生效）");
    }
    Ok(())
}

/// 写入（或覆盖）单个 settings 键，同时刷新 `updated_at`。
#[cfg(feature = "server")]
pub(crate) async fn upsert_setting(
    client: &(impl tokio_postgres::GenericClient + Sync),
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    client
        .execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, NOW())
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
            &[&key, &value],
        )
        .await
        .map_err(AppError::query)?;
    Ok(())
}

/// 一条 SQL 原子写入（或覆盖）多个 settings 键，同时刷新 `updated_at`。
#[cfg(feature = "server")]
pub(crate) async fn upsert_settings(
    client: &(impl tokio_postgres::GenericClient + Sync),
    pairs: &[(&str, String)],
) -> Result<(), AppError> {
    let keys: Vec<&str> = pairs.iter().map(|(key, _)| *key).collect();
    let values: Vec<&str> = pairs.iter().map(|(_, value)| value.as_str()).collect();
    client
        .execute(
            "INSERT INTO settings (key, value, updated_at)
             SELECT k, v, NOW() FROM UNNEST($1::text[], $2::text[]) AS t(k, v)
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
            &[&keys, &values],
        )
        .await
        .map_err(AppError::query)?;
    Ok(())
}

/// 单次索引查询批量读取一组 settings 键。
#[cfg(feature = "server")]
pub(crate) async fn load_setting_values(
    client: &tokio_postgres::Client,
    keys: &[&str],
) -> Result<HashMap<String, String>, AppError> {
    if keys.is_empty() {
        return Ok(HashMap::new());
    }

    let keys: Vec<&str> = keys.to_vec();
    let rows = client
        .query(
            "SELECT key, value FROM settings WHERE key = ANY($1::text[])",
            &[&keys],
        )
        .await
        .map_err(AppError::query)?;

    let mut values = HashMap::with_capacity(rows.len());
    for row in rows {
        values.insert(row.get::<_, String>("key"), row.get::<_, String>("value"));
    }
    Ok(values)
}

/// 从已读取的 settings 映射解析键值，缺失或解析失败时回退默认值。
#[cfg(feature = "server")]
pub(super) fn read_parsed<T: std::str::FromStr>(
    values: &HashMap<String, String>,
    key: &str,
    default: T,
) -> T {
    values
        .get(key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// 从已读取的 settings 映射解析并钳制键值，缺失或解析失败时回退默认值。
#[cfg(feature = "server")]
pub(super) fn read_clamped<T: std::str::FromStr>(
    values: &HashMap<String, String>,
    key: &str,
    default: T,
    clamp: impl FnOnce(T) -> T,
) -> T {
    values
        .get(key)
        .and_then(|v| v.parse().ok())
        .map(clamp)
        .unwrap_or(default)
}

/// 解析单个环境变量并按需钳制后追加到播种列表；非法值告警跳过。
#[cfg(feature = "server")]
pub(super) fn push_env_parsed<T>(
    seeds: &mut Vec<(&'static str, String)>,
    env_key: &str,
    db_key: &'static str,
    transform: impl FnOnce(T) -> T,
    expected: &str,
) where
    T: std::str::FromStr + ToString,
{
    if let Ok(v) = std::env::var(env_key) {
        match v.trim().parse::<T>() {
            Ok(n) => seeds.push((db_key, transform(n).to_string())),
            Err(_) => tracing::warn!("{env_key}={v:?} 非法（期望{expected}），跳过"),
        }
    }
}

/// 解析布尔环境变量并追加到播种列表；非法值告警跳过。
#[cfg(feature = "server")]
pub(super) fn push_env_bool(
    seeds: &mut Vec<(&'static str, String)>,
    env_key: &str,
    db_key: &'static str,
) {
    push_env_parsed::<bool>(seeds, env_key, db_key, std::convert::identity, "true/false");
}

/// 运行时配置读取公共流程：先查 moka 缓存，未命中且有 `DATABASE_URL` 时查库回填，失败回退默认值。
#[cfg(feature = "server")]
pub(crate) async fn runtime_cached_settings<T, FGet, FSet>(
    label: &str,
    cache_get: impl FnOnce() -> FGet,
    cache_set: impl FnOnce(crate::cache::CacheGen, T) -> FSet,
    load: impl for<'a> FnOnce(
        &'a tokio_postgres::Client,
    ) -> Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>,
) -> T
where
    T: Clone + Default,
    FGet: Future<Output = (crate::cache::CacheGen, Option<T>)>,
    FSet: Future<Output = ()>,
{
    let (cache_gen, cached) = cache_get().await;
    if let Some(s) = cached {
        return s;
    }
    let fallback = T::default();
    // 无 DATABASE_URL 时（如单元测试环境）直接回退默认值，避免触发 DB_POOL LazyLock 的防御性 panic。
    if std::env::var("DATABASE_URL").is_err() {
        return fallback;
    }
    match crate::db::pool::get_conn().await {
        Ok(client) => match load(&client).await {
            Ok(s) => {
                cache_set(cache_gen, s.clone()).await;
                s
            }
            Err(e) => {
                tracing::warn!("读取{label}配置失败，回退默认值：{e:?}");
                fallback
            }
        },
        Err(e) => {
            tracing::warn!("获取连接读取{label}配置失败，回退默认值：{e:?}");
            fallback
        }
    }
}

/// 启动期完成全部首次部署环境变量播种，并将 Tier B 配置烘焙进进程级 `OnceLock`。
///
/// 环境变量播种按设计允许告警跳过；Tier B 读取属于启动关键路径，失败直接中止启动。
#[cfg(feature = "server")]
pub(crate) async fn bootstrap_startup_settings(
    client: &tokio_postgres::Client,
) -> Result<(), AppError> {
    let (
        backup,
        upload,
        security,
        image_cache,
        asset_purge,
        rate_limit,
        webp,
        image_limit,
        runner,
        ssr_cache,
    ) = tokio::join!(
        seed_backup_settings_from_env(client),
        seed_upload_settings_from_env(client),
        seed_security_settings_from_env(client),
        seed_image_cache_settings_from_env(client),
        seed_asset_purge_settings_from_env(client),
        seed_rate_limit_from_env(client),
        seed_webp_settings_from_env(client),
        seed_image_limit_settings_from_env(client),
        seed_runner_settings_from_env(client),
        seed_ssr_cache_settings_from_env(client),
    );

    for (name, result) in [
        ("backup", backup),
        ("upload", upload),
        ("security", security),
        ("image_cache", image_cache),
        ("asset_purge", asset_purge),
        ("rate_limit", rate_limit),
        ("webp", webp),
        ("image_limit", image_limit),
        ("runner", runner),
        ("ssr_cache", ssr_cache),
    ] {
        if let Err(error) = result {
            tracing::warn!(setting_group = name, error = ?error, "启动设置环境变量播种失败");
        }
    }

    let (rate_limit, webp, image_limit, runner, ssr_cache) = tokio::join!(
        load_rate_limit_settings(client),
        load_webp_settings(client),
        load_image_limit_settings(client),
        load_runner_settings(client),
        load_ssr_cache_settings(client),
    );

    fn require<T>(res: Result<T, AppError>, label: &str) -> Result<T, AppError> {
        res.map_err(|error| {
            tracing::error!(error = ?error, "{label}启动配置加载失败，拒绝使用默认值");
            error
        })
    }

    crate::config::set_rate_limit(require(rate_limit, "限流")?);
    crate::config::set_webp(require(webp, "WebP ")?);
    crate::config::set_image_limit(require(image_limit, "图片限制")?);
    crate::config::set_runner(require(runner, "代码运行器")?);
    crate::config::set_ssr_cache(require(ssr_cache, "SSR 缓存")?);
    Ok(())
}

pub use backup::*;
pub use groups::*;
pub use runner::*;
pub use security::*;
pub use site::*;
pub use system::*;
pub use trash::*;

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn settings_batch_leaves_existing_values_untouched_if_a_later_key_fails() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db("ygg_mcp_test", "").await;
            // 单个连接上的临时表模拟后续配置写入失败。
            client
                .batch_execute(
                    "CREATE TEMP TABLE settings (
                     key text PRIMARY KEY, value text NOT NULL CHECK (value <> '拒绝'),
                     updated_at timestamptz NOT NULL DEFAULT NOW()
                 );
                 INSERT INTO settings (key, value) VALUES ('app_base_url', 'https://example.com')",
                )
                .await
                .unwrap();
            let result = upsert_settings(
                &**client,
                &[
                    ("app_base_url", "http://example.com".into()),
                    ("cookie_secure", "拒绝".into()),
                ],
            )
            .await;
            let values = load_setting_values(&client, &["app_base_url", "cookie_secure"]).await;
            client
                .batch_execute("DROP TABLE pg_temp.settings")
                .await
                .unwrap();
            assert!(result.is_err());
            let values = values.unwrap();
            assert_eq!(
                values.get("app_base_url").map(String::as_str),
                Some("https://example.com")
            );
            assert!(!values.contains_key("cookie_secure"));
        });
    }
}
