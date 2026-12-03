//! 基于数据库的定时清理后台任务集合（server-only）。
//!
//! 聚合四项轻量定时清理任务：
//! - `run_ip_purge`：每天清理 90 天前评论的 `ip_address` / `user_agent`；
//! - `run_session_cleanup`：每小时删除过期会话并刷新会话缓存；
//! - `run_post_purge`：每天按回收站保留配置物理删除过期回收站文章；
//! - `run_orphan_asset_purge`：每天按孤儿素材保留配置回收无引用素材。

use std::time::Duration;

use crate::api::assets::delete::purge_orphan_assets_impl;
use crate::api::error::{ApiError, AppError};
use crate::api::settings::{load_setting_values, load_trash_settings};
use crate::db::pool::get_conn;
use crate::models::settings::{
    AssetPurgeSettings, DEFAULT_ASSET_ORPHAN_PURGE_ENABLED, DEFAULT_ASSET_ORPHAN_RETENTION_DAYS,
};

const HOURLY: Duration = Duration::from_secs(3600);
const DAILY: Duration = Duration::from_secs(86400);

/// 启动 IP 信息清理循环，每天将 90 天前的评论的 `ip_address` 与 `user_agent` 置空。
pub async fn run_ip_purge() {
    super::run_periodic("ip_purge", DAILY, || async {
        let client = get_conn().await.map_err(AppError::db_conn)?;
        client
            .execute(
                "UPDATE comments SET ip_address = NULL, user_agent = NULL \
                 WHERE created_at < NOW() - INTERVAL '90 days' AND ip_address IS NOT NULL",
                &[],
            )
            .await
            .map_err(AppError::query)?;
        Ok::<(), AppError>(())
    })
    .await;
}

/// 启动会话清理循环，每小时删除 `expires_at < NOW()` 的过期会话并清空会话缓存。
pub async fn run_session_cleanup() {
    super::run_periodic("session_cleanup", HOURLY, || async {
        let client = get_conn().await.map_err(AppError::db_conn)?;
        client
            .execute("DELETE FROM sessions WHERE expires_at < NOW()", &[])
            .await
            .map_err(AppError::query)?;
        // 同时清空内存中的会话缓存，避免已失效会话继续命中。
        crate::cache::SESSION_CACHE.invalidate_all();
        Ok::<(), AppError>(())
    })
    .await;
}

/// 启动回收站自动清理循环，每天按最新配置物理删除超过保留期的回收站文章。
pub async fn run_post_purge() {
    super::run_periodic("post_purge", DAILY, || async {
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let settings = load_trash_settings(&client).await?;
        if !settings.auto_purge_enabled {
            return Ok::<(), AppError>(());
        }
        let n = client
            .execute(
                "DELETE FROM posts WHERE deleted_at IS NOT NULL \
                 AND deleted_at < NOW() - make_interval(days => $1)",
                &[&settings.retention_days],
            )
            .await
            .map_err(AppError::query)?;
        if n > 0 {
            tracing::info!("Post auto-purge: removed {} expired trashed posts", n);
        }
        Ok(())
    })
    .await;
}

/// 启动孤儿素材清理循环，每天按最新配置回收无引用的过期孤儿素材。
pub async fn run_orphan_asset_purge() {
    super::run_periodic("orphan_asset_purge", DAILY, purge_orphans).await;
}

/// 读取配置并删除过期孤儿素材；自动清理关闭时直接返回。
async fn purge_orphans() -> Result<(), ApiError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let values = load_setting_values(
        &client,
        &["asset_orphan_purge_enabled", "asset_orphan_retention_days"],
    )
    .await?;
    // 先归还读配置的连接，清理流程自行取连接开事务。
    drop(client);

    let enabled = values
        .get("asset_orphan_purge_enabled")
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_ASSET_ORPHAN_PURGE_ENABLED);
    if !enabled {
        return Ok(());
    }
    let days = values
        .get("asset_orphan_retention_days")
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_ASSET_ORPHAN_RETENTION_DAYS);

    let res = purge_orphan_assets_impl(AssetPurgeSettings::clamp_retention(days)).await?;
    if res.deleted_count > 0 || res.failures > 0 {
        tracing::info!(
            "Orphan asset purge: removed {} assets, freed {} bytes, {} file failures",
            res.deleted_count,
            res.freed_bytes,
            res.failures
        );
    }
    Ok(())
}
