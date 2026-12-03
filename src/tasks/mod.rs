//! 后台任务调度入口。
//!
//! 所有任务仅在 `server` feature 启用时编译，运行在服务端独立的 tokio 任务中。

#[cfg(feature = "server")]
use std::future::Future;

/// 派生常驻后台任务；任务 panic 时记录日志并终止进程。
///
/// 服务端是 panic=unwind，panic 只会结束所在的 tokio 任务。请求任务这样正合适，
/// 但常驻任务（清理、备份、跨实例缓存同步等）静默退出后没有任何信号，
/// 所以让进程退出，由容器重启恢复。任务正常返回（如配置缺失时提前退出）不受影响。
#[cfg(feature = "server")]
pub fn spawn_supervised(name: &'static str, task: impl Future<Output = ()> + Send + 'static) {
    let handle = tokio::spawn(task);
    tokio::spawn(async move {
        if let Err(error) = handle.await {
            if error.is_panic() {
                tracing::error!(task = name, "后台任务 panic，终止进程以便重启");
                std::process::abort();
            }
        }
    });
}

/// 按固定间隔循环执行后台任务（启动时立即执行一次，随后每 `period` 触发）。
///
/// 任务返回的错误统一记日志，不中断循环。
#[cfg(feature = "server")]
pub(crate) async fn run_periodic<F, Fut, E>(
    name: &'static str,
    period: std::time::Duration,
    mut job: F,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), E>>,
    E: std::fmt::Debug,
{
    let mut ticker = tokio::time::interval(period);
    loop {
        ticker.tick().await;
        if let Err(error) = job().await {
            tracing::error!(task = name, error = ?error, "定时任务执行失败");
        }
    }
}

/// 每天定时自动备份数据库与 uploads 素材，含自动轮转。
#[cfg(feature = "server")]
pub mod backup;
/// 跨节点内容缓存失效通知与断线补偿。
#[cfg(feature = "server")]
pub mod cache_sync;
/// 基于数据库的四项定时清理任务实现。
#[cfg(feature = "server")]
pub mod db_cleanup;
/// 内容变更与启动后清除 EdgeOne 节点上缓存的公开页 HTML。
#[cfg(feature = "server")]
pub mod edge_purge;
/// 定时清理图片磁盘缓存，避免缓存目录无限增长。
#[cfg(feature = "server")]
pub mod image_cache_cleanup;
/// 定时清理评论过期的 IP 与用户代理信息，满足隐私保护要求。
#[cfg(feature = "server")]
pub mod ip_purge {
    pub use super::db_cleanup::run_ip_purge as run_purge;
}
/// 运行日志保留策略裁剪（龄期 + 行数上限），每小时执行。
#[cfg(feature = "server")]
pub mod log_purge;
/// tracing 捕获日志的攒批落库 writer（capture mpsc → logs 表）。
#[cfg(feature = "server")]
pub mod log_writer;
/// 定时物理删除无引用的孤儿素材（评论区匿名传图的主要回收手段）。
#[cfg(feature = "server")]
pub mod orphan_asset_purge {
    pub use super::db_cleanup::run_orphan_asset_purge as run_purge;
}
/// 定时清理回收站中超过保留期的已删除文章。
#[cfg(feature = "server")]
pub mod post_purge {
    pub use super::db_cleanup::run_post_purge as run_purge;
}
/// 定时删除已过期会话，避免 `sessions` 表无限增长。
#[cfg(feature = "server")]
pub mod session_cleanup {
    pub use super::db_cleanup::run_session_cleanup as run_cleanup;
}
/// sysinfo 主机指标（CPU/内存/磁盘）后台采样，server function 只读快照。
#[cfg(feature = "server")]
pub mod sysinfo_sampler;
