//! sysinfo 主机指标后台采样。
//!
//! CPU 使用率需要根据两次采样的差值计算。后台任务定期刷新，HTTP 处理函数只读
//! [`tokio::sync::RwLock`] 快照（毫秒级返回，零采样成本）。
//!
//! 采样间隔由环境变量 `SYSINFO_SAMPLE_SECS` 配置（默认 0.5 秒，支持小数如 0.1）。
//! 快照 DTO [`crate::models::system::SystemSnapshot`] 定义在 [`crate::models::system`]（两端共享）。

use std::sync::LazyLock;
use std::time::Duration;

use crate::models::system::SystemSnapshot;

static SNAPSHOT: LazyLock<tokio::sync::RwLock<SystemSnapshot>> =
    LazyLock::new(|| tokio::sync::RwLock::new(SystemSnapshot::default()));

/// 解析并钳位采样间隔到 `[0.05, 3600]` 秒，过滤 NaN / Inf 避免 `Duration::from_secs_f64` panic。
fn parse_sample_interval(raw: Option<&str>) -> Duration {
    let secs = raw
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite())
        .unwrap_or(0.5)
        .clamp(0.05, 3600.0);
    Duration::from_secs_f64(secs)
}

/// 采样间隔，由环境变量 `SYSINFO_SAMPLE_SECS` 配置，默认 0.5 秒，范围 `[0.05, 3600]` 秒。
fn sample_interval() -> Duration {
    let raw = std::env::var("SYSINFO_SAMPLE_SECS").ok();
    parse_sample_interval(raw.as_deref())
}

/// 启动后台采样任务。应在 main 启动流程（migrate 之后、serve 之前）调用一次。
///
/// CPU% 需两次采样 delta，故循环里先 refresh 再 sleep 再 refresh 才有有效值。
pub fn spawn_sampler() {
    crate::tasks::spawn_supervised("sysinfo_sampler", async move {
        use sysinfo::{Disks, System};

        let mut sys = match System::new() {
            Ok(sys) => sys,
            Err(error) => {
                tracing::warn!("sysinfo 不支持当前系统，主机指标保持默认值: {error}");
                return;
            }
        };
        let interval = sample_interval();
        // 首次 refresh 建立基线，CPU% 在下一轮才有意义。
        sys.refresh_cpu_usage();
        let mut disks = Disks::new_with_refreshed_list().ok();

        loop {
            tokio::time::sleep(interval).await;
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            if let Some(d) = disks.as_mut() {
                d.refresh(true);
            }
            let load = System::load_average().unwrap_or_default();

            // 主磁盘：取空间最大的盘（通常是数据盘）。
            let (disk_total, disk_available) = disks
                .iter()
                .flat_map(|disks| disks.iter())
                .max_by_key(|d| d.total_space())
                .map(|d| (d.total_space(), d.available_space()))
                .unwrap_or((0, 0));

            let snap = SystemSnapshot {
                cpu_usage: sys.global_cpu_usage(),
                load_avg_1: load.one,
                total_memory: sys.total_memory(),
                used_memory: sys.used_memory(),
                disk_total,
                disk_available,
                os_name: System::long_os_version().unwrap_or_default(),
                kernel_version: System::kernel_version().unwrap_or_default(),
                uptime_secs: System::uptime().unwrap_or_default(),
            };
            *SNAPSHOT.write().await = snap;
        }
    });
}

/// 读取最新快照（只读，毫秒级返回，不触发采样）。
pub async fn read_snapshot() -> SystemSnapshot {
    SNAPSHOT.read().await.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_interval_guards_non_finite_and_extreme_values() {
        assert_eq!(parse_sample_interval(None), Duration::from_millis(500));
        assert_eq!(
            parse_sample_interval(Some("NaN")),
            Duration::from_millis(500)
        );
        assert_eq!(
            parse_sample_interval(Some("inf")),
            Duration::from_millis(500)
        );
        assert_eq!(
            parse_sample_interval(Some("-inf")),
            Duration::from_millis(500)
        );
        assert_eq!(parse_sample_interval(Some("-5")), Duration::from_millis(50));
        assert_eq!(
            parse_sample_interval(Some("0.01")),
            Duration::from_millis(50)
        );
        assert_eq!(
            parse_sample_interval(Some("1e300")),
            Duration::from_secs(3600)
        );
        assert_eq!(
            parse_sample_interval(Some("0.25")),
            Duration::from_millis(250)
        );
    }
}
