//! 运行日志实时流 SSE 端点：`GET /api/logs/stream?levels=ERROR,WARN&target=X&q=Y`。
//!
//! 鉴权走 [`crate::api::auth::require_admin_from_headers`]：从 cookie 取 session，校验管理员。
//! 事件类型：
//! - `log`：JSON [`LogEntry`]（实时事件尚未落库，`id` 恒为 0，不可用作游标）；
//! - `gap`：broadcast 通道满导致本连接丢事件（`Lagged`），data 为丢失条数文本。
//!
//! 过滤按连接参数在服务端完成：levels 逗号分隔（白名单校验，非法级别静默忽略，
//! 空 = 全部）；target 精确匹配；q 为 message 大小写不敏感子串。
//! keep-alive comment 每 15s 一次，防反向代理超时关闭空闲连接。

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::StreamExt;
use serde::Deserialize;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::BroadcastStream;

use crate::api::logs::capture::{self, LogRecord};
use crate::models::log::LogEntry;

/// SSE 查询参数：`?levels=ERROR,WARN&target=X&q=Y`（全部可选）。
#[derive(Deserialize)]
pub struct LogStreamQuery {
    pub levels: Option<String>,
    pub target: Option<String>,
    pub q: Option<String>,
}

/// SSE handler：cookie admin 鉴权后 subscribe 广播通道，按连接参数过滤推送。
pub async fn log_stream(
    headers: HeaderMap,
    Query(q): Query<LogStreamQuery>,
) -> Result<Sse<impl futures::Stream<Item = Result<Event, Infallible>>>, (StatusCode, String)> {
    // 鉴权：cookie → session → admin
    crate::api::auth::require_admin_from_headers(&headers)
        .await
        .map_err(|(status, msg)| (status, msg.to_string()))?;

    // levels：未传或为空串 → None（全部级别）；显式传入但全部非法 → Some(vec![])（不匹配任何日志，
    // 避免非法过滤条件静默退化为全量推送）。
    let levels = parse_level_filter(q.levels.as_deref());
    let target = q
        .target
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    // q 预转小写，匹配时对 message 做大小写不敏感子串（语义对齐 SQL ILIKE）。
    let needle =
        q.q.map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());

    let stream = BroadcastStream::new(capture::subscribe_live()).filter_map(move |item| {
        std::future::ready(
            match item {
                Ok(record) => {
                    if !matches_filters(&record, levels.as_deref(), &target, &needle) {
                        None
                    } else {
                        let entry = LogEntry {
                            // 实时事件尚未落库，无数据库 id；前端勿用它做游标。
                            id: 0,
                            ts: record.ts,
                            level: record.level,
                            target: record.target,
                            message: record.message,
                        };
                        Some(
                            Event::default()
                                .event("log")
                                .json_data(entry)
                                .unwrap_or_else(|_| Event::default().event("log").data("{}")),
                        )
                    }
                }
                // 消费太慢被广播通道覆盖：通知前端有缺口（应重新拉历史页兜底）。
                Err(BroadcastStreamRecvError::Lagged(n)) => Some(
                    Event::default()
                        .event("gap")
                        .data(format!("missed {n} log events")),
                ),
            }
            .map(Ok),
        )
    });

    // 退出时主动结束，否则这条永不结束的响应会拖住优雅关闭。
    let stream = stream.take_until(crate::shutdown::requested());
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}

/// 解析 `levels` 查询参数：`None` 表示不过滤，`Some(list)` 表示仅放行列表内级别
/// （若显式传入了非空参数但全部非法，返回 `Some(vec![])` 以拦截全部事件而非放宽到全量）。
fn parse_level_filter(raw: Option<&str>) -> Option<Vec<String>> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed: Vec<String> = raw
        .split(',')
        .map(|l| l.trim().to_uppercase())
        .filter(|l| super::VALID_LEVELS.contains(&l.as_str()))
        .collect();
    Some(parsed)
}

/// 按连接参数过滤单条记录。
fn matches_filters(
    record: &LogRecord,
    levels: Option<&[String]>,
    target: &Option<String>,
    needle: &Option<String>,
) -> bool {
    if let Some(allowed) = levels {
        if !allowed.iter().any(|l| l == &record.level) {
            return false;
        }
    }
    if let Some(t) = target {
        if &record.target != t {
            return false;
        }
    }
    if let Some(n) = needle {
        if !record.message.to_lowercase().contains(n.as_str()) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(level: &str, target: &str, message: &str) -> LogRecord {
        LogRecord {
            ts: chrono::Utc::now(),
            level: level.to_string(),
            target: target.to_string(),
            message: message.to_string(),
        }
    }

    #[test]
    fn empty_filters_match_everything() {
        let r = record("INFO", "yggdrasil::api::posts", "hello");
        assert!(matches_filters(&r, None, &None, &None));
        assert!(parse_level_filter(None).is_none());
        assert!(parse_level_filter(Some("  ")).is_none());
    }

    #[test]
    fn invalid_levels_filter_matches_nothing() {
        let r = record("ERROR", "t", "m");
        let parsed = parse_level_filter(Some("INVALID,BOGUS"));
        assert_eq!(parsed.as_deref(), Some(&[][..]));
        assert!(!matches_filters(&r, parsed.as_deref(), &None, &None));
    }

    #[test]
    fn level_filter_matches_whitelist() {
        let r = record("WARN", "t", "m");
        let levels = vec!["ERROR".to_string(), "WARN".to_string()];
        assert!(matches_filters(&r, Some(&levels), &None, &None));
        let levels = vec!["ERROR".to_string()];
        assert!(!matches_filters(&r, Some(&levels), &None, &None));
    }

    #[test]
    fn target_filter_is_exact() {
        let r = record("INFO", "yggdrasil::api::posts", "m");
        assert!(matches_filters(
            &r,
            None,
            &Some("yggdrasil::api::posts".to_string()),
            &None
        ));
        assert!(!matches_filters(
            &r,
            None,
            &Some("yggdrasil::api".to_string()),
            &None
        ));
    }

    #[test]
    fn query_filter_is_case_insensitive_substring() {
        let r = record("INFO", "t", "Database Migration Failed");
        assert!(matches_filters(
            &r,
            None,
            &None,
            &Some("migration failed".to_string())
        ));
        assert!(!matches_filters(
            &r,
            None,
            &None,
            &Some("backup".to_string())
        ));
    }
}
