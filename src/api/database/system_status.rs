#![allow(clippy::unused_unit, deprecated)]

//! 服务器状态聚合查询（只读）：应用内指标 + 主机层指标。
//!
//! 应用内：DB 连接池、moka 缓存命中率、活跃会话数、进程运行时间。
//! 主机层：sysinfo 后台采样快照（CPU/内存/磁盘/load），由 [`crate::tasks::sysinfo_sampler`] 维护。

use crate::api::error::ApiError;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::cache::cache_stats;
#[cfg(feature = "server")]
use crate::db::pool::{get_conn, DB_POOL};

/// 单个缓存的统计快照（前端展示用）。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CacheStat {
    pub name: String,
    pub entry_count: u64,
    pub hits: u64,
    pub misses: u64,
    /// 命中率（0.0–1.0）。
    pub hit_rate: f64,
}

/// 服务器状态聚合数据。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ServerStatus {
    /// 进程运行时间（秒）。
    pub uptime_secs: u64,
    /// DB 连接池总大小（已创建连接数）。
    pub pool_size: usize,
    /// 连接池最大容量。
    pub pool_max_size: usize,
    /// 当前空闲可用连接数。
    pub pool_available: usize,
    /// 正在等待获取连接的请求数。
    pub pool_waiting: usize,
    /// 有效会话数（sessions 表 expires_at > now()）。
    pub active_sessions: i64,
    /// 主机层指标快照（CPU/内存/磁盘等）。
    pub host: crate::models::system::SystemSnapshot,
    /// 各缓存命中率与条目数。
    pub caches: Vec<CacheStat>,
}

/// 进程启动时刻（LazyLock），用于计算运行时间。
#[cfg(feature = "server")]
static STARTED_AT: std::sync::LazyLock<std::time::Instant> =
    std::sync::LazyLock::new(std::time::Instant::now);

admin_endpoint! {
    GetServerStatus, "get_server_status", get_server_status_request(headers);
    /// 获取服务器状态（只读，管理员）。
    pub async fn get_server_status() -> Result<ServerStatus, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        load_server_status().await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_server_status() -> Result<ServerStatus, ApiError> {
    let pool_status = DB_POOL.status();
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let active_sessions: i64 = client
        .query_one(
            "SELECT count(*) FROM sessions WHERE expires_at > now()",
            &[],
        )
        .await
        .map_err(AppError::query)?
        .get(0);

    let uptime_secs = STARTED_AT.elapsed().as_secs();
    let host = crate::tasks::sysinfo_sampler::read_snapshot().await;
    let caches = cache_stats()
        .into_iter()
        .map(|s| CacheStat {
            name: s.name.to_string(),
            entry_count: s.entry_count,
            hits: s.hits,
            misses: s.misses,
            hit_rate: s.hit_rate,
        })
        .collect();

    Ok(ServerStatus {
        uptime_secs,
        pool_size: pool_status.size,
        pool_max_size: pool_status.max_size,
        pool_available: pool_status.available,
        pool_waiting: pool_status.waiting,
        active_sessions,
        host,
        caches,
    })
}
