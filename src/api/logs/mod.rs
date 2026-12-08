//! 运行日志查看器接口。
//!
//! - 本文件：5 个 Leptos server function（查询 / 导出 / target 列表 / 设置读写），
//!   双目标编译，DB 逻辑 gate 在 `#[cfg(feature = "server")]` 块内。
//! - [`crate::api::logs::capture`]：进程内 tracing Layer（日志捕获 mpsc/broadcast），server-only。
//! - [`crate::api::logs::sse`]：`GET /api/logs/stream` 实时流 axum handler，server-only。
//!
//! 数据源：logs 表（迁移 025），由 [`crate::tasks::log_writer`] 批量写入、
//! [`crate::tasks::log_purge`] 按保留策略裁剪。

#![allow(clippy::unused_unit, deprecated)]

use crate::api::error::ApiError;
use crate::models::log::{LogSettings, LogsPage};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::log::LogEntry;
#[cfg(feature = "server")]
use std::fmt::Write as _;

#[cfg(feature = "server")]
pub mod capture;
#[cfg(feature = "server")]
pub mod sse;

/// 日志级别白名单（大写）。levels 空 vec = 全部级别。
#[cfg(feature = "server")]
pub(crate) const VALID_LEVELS: [&str; 5] = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"];

/// `get_logs` 单页条数上限。
#[cfg(feature = "server")]
const MAX_PAGE_LIMIT: i32 = 500;

/// `export_logs` 总行数上限。
#[cfg(feature = "server")]
const EXPORT_MAX_ROWS: i64 = 10_000;

/// 规范化后的日志筛选条件（levels 已白名单校验，target/query 已 trim）。
#[cfg(feature = "server")]
struct LogFilter {
    levels: Vec<String>,
    target: Option<String>,
    query: Option<String>,
}

#[cfg(feature = "server")]
impl LogFilter {
    /// 规范化 + 白名单校验：级别 trim 后大写，不在白名单内返回 BadRequest。
    fn new(
        levels: Vec<String>,
        target: Option<String>,
        query: Option<String>,
    ) -> Result<Self, AppError> {
        let levels: Vec<String> = levels
            .iter()
            .map(|l| l.trim().to_uppercase())
            .filter(|l| !l.is_empty())
            .collect();
        for l in &levels {
            if !VALID_LEVELS.contains(&l.as_str()) {
                return Err(AppError::BadRequest(format!("非法日志级别: {l}")));
            }
        }
        Ok(Self {
            levels,
            target: target
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            query: query
                .map(|q| q.trim().to_string())
                .filter(|q| !q.is_empty()),
        })
    }

    /// 生成 WHERE 片段与参数列表（参数按出现顺序编号，$1 起；全部参数化，无拼接值）。
    /// 返回 (conditions, params)，调用方追加自己的条件后 join 成 WHERE。
    fn conditions(&self) -> (Vec<String>, Vec<&(dyn tokio_postgres::types::ToSql + Sync)>) {
        let mut conditions: Vec<String> = Vec::new();
        let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = Vec::new();
        if !self.levels.is_empty() {
            params.push(&self.levels);
            conditions.push(format!("level = ANY(${})", params.len()));
        }
        if let Some(t) = &self.target {
            params.push(t);
            conditions.push(format!("target = ${}", params.len()));
        }
        if let Some(q) = &self.query {
            params.push(q);
            conditions.push(format!("message ILIKE '%' || ${} || '%'", params.len()));
        }
        (conditions, params)
    }
}

/// 把 conditions 拼成 WHERE 子句（无条件时为空串）。
#[cfg(feature = "server")]
fn where_clause(conditions: &[String]) -> String {
    if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    }
}

admin_endpoint! {
    GetLogs, "get_logs", get_logs_request(headers);
    /// 分页查询运行日志（id DESC 游标分页）。
    ///
    /// - `levels`：级别白名单过滤，空 vec = 全部；
    /// - `target`：精确匹配 tracing target；
    /// - `query`：message 子串匹配（参数化 ILIKE）；
    /// - `before_id`：游标（`WHERE id < before_id`），None = 从最新开始；
    /// - `limit`：clamp 到 1..=500。
    pub async fn get_logs(
        levels: Vec<String>,
        target: Option<String>,
        query: Option<String>,
        before_id: Option<i64>,
        limit: i32,
    ) -> Result<LogsPage, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        load_history(levels, target, query, before_id, limit).await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_history(
    levels: Vec<String>,
    target: Option<String>,
    query: Option<String>,
    before_id: Option<i64>,
    limit: i32,
) -> Result<LogsPage, ApiError> {
    let filter = LogFilter::new(levels, target, query)?;
    let limit = limit.clamp(1, MAX_PAGE_LIMIT) as i64;
    let client = get_conn().await.map_err(AppError::db_conn)?;

    let (mut conditions, mut params) = filter.conditions();
    if let Some(before) = &before_id {
        params.push(before);
        conditions.push(format!("id < ${}", params.len()));
    }
    params.push(&limit);
    let limit_idx = params.len();

    let rows = client
        .query(
            &format!(
                "SELECT id, ts, level, target, message FROM logs {} \
                 ORDER BY id DESC LIMIT ${limit_idx}",
                where_clause(&conditions)
            ),
            &params,
        )
        .await
        .map_err(AppError::query)?;

    let entries: Vec<LogEntry> = rows
        .iter()
        .map(|r| LogEntry {
            id: r.get(0),
            ts: r.get(1),
            level: r.get(2),
            target: r.get(3),
            message: r.get(4),
        })
        .collect();

    // 满页才给游标：最后一行的 id 即下一页的 before_id。
    let next_cursor = if entries.len() as i64 == limit {
        entries.last().map(|e| e.id)
    } else {
        None
    };

    Ok(LogsPage {
        entries,
        next_cursor,
        dropped: capture::dropped_count(),
    })
}

admin_endpoint! {
    ExportLogs, "export_logs", export_logs_request(headers);
    /// 导出运行日志为纯文本（每行 `[RFC3339] LEVEL target: message`），按 id ASC，上限 10000 行。
    pub async fn export_logs(
        levels: Vec<String>,
        target: Option<String>,
        query: Option<String>,
    ) -> Result<String, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let filter = LogFilter::new(levels, target, query)?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let (conditions, params) = filter.conditions();

        let rows = client
            .query(
                &format!(
                    "SELECT id, ts, level, target, message FROM logs {} \
                     ORDER BY id ASC LIMIT {EXPORT_MAX_ROWS}",
                    where_clause(&conditions)
                ),
                &params,
            )
            .await
            .map_err(AppError::query)?;

        let mut out = String::new();
        for r in &rows {
            let ts: chrono::DateTime<chrono::Utc> = r.get(1);
            let level: String = r.get(2);
            let target: String = r.get(3);
            let message: String = r.get(4);
            let _ = writeln!(
                out,
                "[{}] {} {}: {}",
                ts.to_rfc3339(),
                level,
                target,
                message
            );
        }
        Ok(out)
    }
}

admin_endpoint! {
    GetLogTargets, "get_log_targets", get_log_targets_request(headers);
    /// 日志 target 去重列表（moka 缓存 60s TTL）。
    pub async fn get_log_targets() -> Result<Vec<String>, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        load_targets().await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_targets() -> Result<Vec<String>, ApiError> {
    let (cache_gen, cached) = crate::cache::get_log_targets().await;
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let rows = client
        .query("SELECT DISTINCT target FROM logs ORDER BY target", &[])
        .await
        .map_err(AppError::query)?;
    let targets: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
    crate::cache::set_log_targets(cache_gen, targets.clone()).await;
    Ok(targets)
}

admin_endpoint! {
    GetLogSettings, "get_log_settings", get_log_settings_request(headers);
    /// 读取日志查看器配置（缺失键回退默认值）。
    pub async fn get_log_settings() -> Result<LogSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;

        let retention_days: i32 = client
            .query_opt(
                "SELECT value FROM settings WHERE key = 'logs_retention_days'",
                &[],
            )
            .await
            .map_err(AppError::query)?
            .and_then(|r| r.get::<_, String>("value").parse().ok())
            .unwrap_or(crate::models::log::DEFAULT_LOGS_RETENTION_DAYS);

        let max_rows: i32 = client
            .query_opt(
                "SELECT value FROM settings WHERE key = 'logs_max_rows'",
                &[],
            )
            .await
            .map_err(AppError::query)?
            .and_then(|r| r.get::<_, String>("value").parse().ok())
            .unwrap_or(crate::models::log::DEFAULT_LOGS_MAX_ROWS);

        Ok(LogSettings {
            retention_days: LogSettings::clamp_retention(retention_days),
            max_rows: LogSettings::clamp_max_rows(max_rows),
        })
    }
}

admin_endpoint! {
    UpdateLogSettings, "update_log_settings", update_log_settings_request(headers);
    /// 更新日志查看器配置（钳制到合法范围后写入）。
    pub async fn update_log_settings(
        retention_days: i32,
        max_rows: i32,
    ) -> Result<LogSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        let retention_days = LogSettings::clamp_retention(retention_days);
        let max_rows = LogSettings::clamp_max_rows(max_rows);

        let client = get_conn().await.map_err(AppError::db_conn)?;
        crate::api::settings::upsert_setting(
            &**client,
            "logs_retention_days",
            &retention_days.to_string(),
        )
        .await?;
        crate::api::settings::upsert_setting(&**client, "logs_max_rows", &max_rows.to_string()).await?;

        // target 在 capture 排除名单内：此日志只到控制台，不进查看器管道。
        tracing::info!(
            "Log settings updated: retention_days={}, max_rows={}",
            retention_days,
            max_rows
        );

        Ok(LogSettings {
            retention_days,
            max_rows,
        })
    }
}
