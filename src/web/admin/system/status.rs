use askama::Template;

use crate::api::database::{
    status::{load_db_status, DbStatus},
    system_status::{load_server_status, ServerStatus},
};
use crate::utils::format_bytes;

#[derive(Template)]
#[template(path = "admin/system/admin_system_status.html")]
pub(super) struct StatusView {
    title: &'static str,
    metrics: Vec<Metric>,
    details: Details,
}

enum Details {
    Server(Vec<CacheRow>),
    Database(DatabaseDetails),
    Unavailable,
}

struct Metric {
    label: &'static str,
    value: String,
    meta: String,
    meter: Option<Meter>,
    mono: bool,
    small: bool,
}

impl Metric {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            meta: String::new(),
            meter: None,
            mono: false,
            small: false,
        }
    }

    fn meta(mut self, text: impl Into<String>) -> Self {
        self.meta = text.into();
        self
    }

    fn meter(mut self, pct: f64) -> Self {
        self.meter = Some(Meter::new(pct, false));
        self
    }
}

struct Meter {
    ratio: String,
    warning: bool,
}

impl Meter {
    fn new(pct: f64, calm: bool) -> Self {
        let pct = pct.clamp(0.0, 100.0);
        Self {
            ratio: format!("{:.4}", pct / 100.0),
            warning: !calm && pct >= 80.0,
        }
    }
}

struct CacheRow {
    name: String,
    entries: u64,
    hits: u64,
    misses: u64,
    rate: String,
    meter: Meter,
}

struct DatabaseDetails {
    tables: Vec<TableRow>,
    indexes: Vec<IndexRow>,
    connections: Vec<ConnectionRow>,
}

struct TableRow {
    name: String,
    rows: String,
    data_size: String,
    index_size: String,
    total_size: String,
    dead: i64,
    meter: Meter,
}

struct IndexRow {
    name: String,
    table: String,
    size: String,
}

struct ConnectionRow {
    pid: i32,
    user: String,
    state: String,
    duration: String,
    query: Option<String>,
}

pub(super) async fn server_status() -> StatusView {
    let title = "服务器状态加载失败";
    let Ok(status) = load_server_status().await else {
        return StatusView::unavailable(title);
    };
    server_view(title, status)
}

pub(super) async fn database_status() -> StatusView {
    let title = "数据库状态加载失败";
    let Ok(status) = load_db_status().await else {
        return StatusView::unavailable(title);
    };
    database_view(title, status)
}

impl StatusView {
    fn unavailable(title: &'static str) -> Self {
        Self {
            title,
            metrics: Vec::new(),
            details: Details::Unavailable,
        }
    }
}

fn server_view(title: &'static str, s: ServerStatus) -> StatusView {
    let mem = percent(s.host.used_memory as f64, s.host.total_memory as f64);
    let used = s.host.disk_total.saturating_sub(s.host.disk_available);
    let disk = percent(used as f64, s.host.disk_total as f64);
    let mut os = Metric::new("宿主系统", s.host.os_name).meta(s.host.kernel_version);
    os.small = true;
    let metrics = vec![
        Metric::new("运行时间", format_uptime(s.uptime_secs))
            .meta(format!("主机已运行 {}", format_uptime(s.host.uptime_secs))),
        Metric::new("应用 CPU", format!("{:.1}%", s.host.cpu_usage))
            .meter(f64::from(s.host.cpu_usage)),
        Metric::new("内存", format_bytes(s.host.used_memory as i64))
            .meta(format!("共 {}", format_bytes(s.host.total_memory as i64)))
            .meter(mem),
        Metric::new("磁盘", format!("{disk:.0}%"))
            .meta(format!(
                "剩余 {}",
                format_bytes(s.host.disk_available as i64)
            ))
            .meter(disk),
        Metric::new("平均负载", format!("{:.2}", s.host.load_avg_1)).meta("1 分钟"),
        Metric::new(
            "数据库连接池",
            format!("{} / {}", s.pool_size, s.pool_max_size),
        )
        .meta(format!(
            "空闲 {} · 等待 {}",
            s.pool_available, s.pool_waiting
        ))
        .meter(percent(s.pool_size as f64, s.pool_max_size as f64)),
        Metric::new("活跃会话", s.active_sessions.to_string()).meta("未过期的登录"),
        os,
    ];
    let caches = s
        .caches
        .into_iter()
        .map(|c| CacheRow {
            name: c.name,
            entries: c.entry_count,
            hits: c.hits,
            misses: c.misses,
            rate: format!("{:.0}%", c.hit_rate * 100.0),
            meter: Meter::new(c.hit_rate * 100.0, true),
        })
        .collect();
    StatusView {
        title,
        metrics,
        details: Details::Server(caches),
    }
}

fn database_view(title: &'static str, s: DbStatus) -> StatusView {
    let mut version = Metric::new(
        "迁移版本",
        s.migration_version.unwrap_or_else(|| "—".into()),
    );
    version.mono = true;
    let metrics = vec![
        Metric::new("数据库大小", format_bytes(s.db_size_bytes)),
        Metric::new(
            "连接",
            format!("{} / {}", s.total_connections, s.max_connections),
        )
        .meta(format!("活跃 {}", s.active_connections.len()))
        .meter(percent(
            f64::from(s.total_connections),
            f64::from(s.max_connections.max(1)),
        )),
        Metric::new("数据表", s.tables.len().to_string()),
        version,
    ];
    let largest = s
        .tables
        .iter()
        .map(|t| t.total_size_bytes)
        .max()
        .unwrap_or(0)
        .max(1);
    let tables = s
        .tables
        .into_iter()
        .map(|t| TableRow {
            name: t.name,
            rows: if t.row_count_estimated {
                format!("~{}", t.row_count)
            } else {
                t.row_count.to_string()
            },
            data_size: format_bytes(t.table_size_bytes),
            index_size: format_bytes(t.index_size_bytes),
            total_size: format_bytes(t.total_size_bytes),
            dead: t.dead_tuples,
            meter: Meter::new(percent(t.total_size_bytes as f64, largest as f64), true),
        })
        .collect();
    let indexes = s
        .top_indexes
        .into_iter()
        .map(|i| IndexRow {
            name: i.name,
            table: i.table_name,
            size: format_bytes(i.size_bytes),
        })
        .collect();
    let connections = s
        .active_connections
        .into_iter()
        .map(|c| ConnectionRow {
            pid: c.pid,
            user: c.user,
            state: c.state.unwrap_or_else(|| "—".into()),
            duration: c
                .query_duration_secs
                .map(|d| format!("{d:.1} 秒"))
                .unwrap_or_else(|| "—".into()),
            query: c.query,
        })
        .collect();
    StatusView {
        title,
        metrics,
        details: Details::Database(DatabaseDetails {
            tables,
            indexes,
            connections,
        }),
    }
}

fn format_uptime(secs: u64) -> String {
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d} 天 {h} 小时")
    } else if h > 0 {
        format!("{h} 小时 {m} 分")
    } else if m > 0 {
        format!("{m} 分")
    } else {
        format!("{secs} 秒")
    }
}

fn percent(part: f64, whole: f64) -> f64 {
    if whole <= 0.0 {
        0.0
    } else {
        (part / whole * 100.0).clamp(0.0, 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{format_uptime, percent};

    #[test]
    fn uptime_reads_in_largest_two_units() {
        assert_eq!(format_uptime(42), "42 秒");
        assert_eq!(format_uptime(180), "3 分");
        assert_eq!(format_uptime(3 * 3600 + 120), "3 小时 2 分");
        assert_eq!(format_uptime(6 * 86400 + 4 * 3600), "6 天 4 小时");
    }

    #[test]
    fn percent_handles_zero_total() {
        assert_eq!(percent(1.0, 0.0), 0.0);
        assert_eq!(percent(1.0, 4.0), 25.0);
        assert_eq!(percent(9.0, 4.0), 100.0);
    }
}
