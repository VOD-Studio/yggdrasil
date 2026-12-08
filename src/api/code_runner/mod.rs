//! 代码运行接口（Code Runner）。
//!
//! JSON 接口与 SSE 共享请求、状态和结果类型。执行、语言注册、进度与容器就绪分别由子模块处理。

use crate::infra::runner_config::ResourceLimits;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// 一次代码执行请求。
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ExecRequest {
    /// 语言标识（与 [`crate::api::code_runner::languages::LANGUAGES`] 的 key 对应）。
    pub language: String,
    /// 源代码文本。
    pub source: String,
    /// 作者/读者可覆盖的资源限制；最终仍会被 [`crate::infra::runner_config::clamp_limits`] 钳制。
    pub overrides: Option<ResourceLimits>,
}

/// 执行状态枚举。
///
/// 既用于任务当前状态（[`ExecTask::status`]），也用于最终结果（[`ExecResult::status`]）。
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub enum ExecStatus {
    /// 已入队，等待并发槽位。
    Queued,
    /// 已获得槽位，容器运行中。
    Running,
    /// 正常结束且退出码为 0。
    Success,
    /// 超过 timeout_secs 被强制终止。
    Timeout,
    /// 触发内核 OOM killer。
    OomKilled,
    /// 容器执行出错（非 0 退出码）。
    Error,
    /// 系统层失败（拉起容器异常、排队超时等）。
    Failed,
    /// 触发速率限制。
    ///
    /// D8：服务端从不构造此变体（限流在 insert 前直接拒绝，返回 429）。
    /// 保留供前端 ExecStatus label 反序列化兼容；勿在服务端 match 依赖它。
    RateLimited,
}

/// 一次执行的最终结果。
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ExecResult {
    pub status: ExecStatus,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i64>,
    pub duration_ms: u64,
    pub language: String,
}

/// 任务条目，供前端轮询查询执行进度。
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ExecTask {
    pub id: String,
    pub status: ExecStatus,
    /// 人类可读的当前阶段描述（如「启动容器」「执行完毕」）。
    pub stage: String,
    pub created_at: DateTime<Utc>,
    /// 终态时填充。
    pub result: Option<ExecResult>,
}

pub mod execute;
pub mod languages;
pub mod progress;
pub mod readiness;
pub mod sse;
