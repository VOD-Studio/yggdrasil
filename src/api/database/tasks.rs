//! 备份/恢复的异步任务进度表（DashMap）。
//!
//! create_backup/restore_backup 立即返回 task_id，后台任务跑时通过
//! `update` 更新进度，前端轮询 /api/get_task_progress。
//! 已完成超过 1 小时的任务惰性清理，避免内存累积。

use crate::api::error::ApiError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::api::error::AppError;
use dashmap::DashMap;
use std::sync::LazyLock;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub enum TaskKind {
    Backup,
    Restore,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub enum TaskStatus {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct TaskProgress {
    pub id: String,
    pub kind: TaskKind,
    pub stage: String,
    pub percent: u8,
    pub detail: Option<String>,
    pub status: TaskStatus,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    /// 终态完成时间（用于按完成时刻而非创建时刻清理，避免长任务刚完成即被驱逐）。
    #[serde(skip)]
    pub finished_at: Option<DateTime<Utc>>,
    /// 完成后的备份文件名（下载/恢复用）。
    pub result_filename: Option<String>,
}

static TASKS: LazyLock<DashMap<String, TaskProgress>> = LazyLock::new(DashMap::new);

/// 注册新任务（初始 Running，0%）。
///
/// pub(crate)：定时备份调度任务（[`crate::tasks::backup`]）也需要注册，
/// 让 admin 打开面板时能看到进行中的自动备份。
pub(crate) fn insert(id: String, kind: TaskKind) {
    gc_old();
    TASKS.insert(
        id.clone(),
        TaskProgress {
            id,
            kind,
            stage: "排队中".to_string(),
            percent: 0,
            detail: None,
            status: TaskStatus::Running,
            error: None,
            created_at: Utc::now(),
            finished_at: None,
            result_filename: None,
        },
    );
}

/// 更新任务进度（内部统一入口）。
fn update(
    id: &str,
    stage: &str,
    percent: u8,
    status: TaskStatus,
    detail: Option<String>,
    error: Option<String>,
    result_filename: Option<String>,
) {
    if let Some(mut p) = TASKS.get_mut(id) {
        p.stage = stage.to_string();
        p.percent = percent;
        p.status = status;
        p.detail = detail;
        p.error = error;
        p.result_filename = result_filename;
        if matches!(p.status, TaskStatus::Done | TaskStatus::Failed) {
            p.finished_at = Some(Utc::now());
        }
    }
}

pub(super) fn progress(id: &str, stage: &str, percent: u8) {
    update(id, stage, percent, TaskStatus::Running, None, None, None);
}

pub(super) fn fail(id: &str, stage: &str, error: impl Into<String>) {
    update(
        id,
        stage,
        100,
        TaskStatus::Failed,
        None,
        Some(error.into()),
        None,
    );
}

pub(super) fn finish(
    id: &str,
    stage: &str,
    detail: Option<String>,
    result_filename: Option<String>,
) {
    update(
        id,
        stage,
        100,
        TaskStatus::Done,
        detail,
        None,
        result_filename,
    );
}

/// 惰性清理已完成超过 1 小时的任务（查询和新建任务时均会触发）。
fn gc_old() {
    let cutoff = Utc::now() - chrono::Duration::hours(1);
    TASKS.retain(|_, p| {
        let is_terminal = matches!(p.status, TaskStatus::Done | TaskStatus::Failed);
        let ended_at = p.finished_at.unwrap_or(p.created_at);
        !(is_terminal && ended_at < cutoff)
    });
}

/// 查询任务进度（轮询用）。
pub(crate) async fn get_task_progress_request(
    headers: Option<&http::HeaderMap>,
    task_id: String,
) -> Result<TaskProgress, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;
    gc_old();
    TASKS
        .get(&task_id)
        .map(|p| p.clone())
        .ok_or_else(|| AppError::NotFound("任务不存在").into())
}
