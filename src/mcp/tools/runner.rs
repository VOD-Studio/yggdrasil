//! 代码运行器 MCP 工具：在容器沙箱内执行代码，同步返回完整输出。
//!
//! 复用 `src/api/code_runner/execute.rs::execute_once`（语言归一化 → 信号量排队 →
//! `clamp_limits` → 容器运行 → 错误分类），但同步返回完整 stdout/stderr，不经过
//! task_id / 轮询 / SSE。
//!
//! 鉴权与限流：MCP 走 bearer token → admin 作用域（跳过 IP 速率限制），仍受并发槽、
//! 资源钳制与源码大小校验约束。

#![cfg(feature = "server")]

use rmcp::handler::server::tool::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{schemars, tool, tool_router, ErrorData as McpError};
use serde::{Deserialize, Serialize};

use super::common::{ok_json, require_admin};
use crate::api::code_runner::execute::{execute_once, ExecQueueError};
use crate::api::code_runner::languages::is_supported_lang;
use crate::api::code_runner::{ExecRequest, ExecStatus};
use crate::infra::runner_config::RUNNER_CONFIG;

/// `run_code` 入参。
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RunCodeParams {
    /// 语言标识（支持别名归一化：js/javascript→node、ts/typescript→bun、rs→rust；
    /// canonical: python/node/go/rust/bun）。
    pub language: String,
    /// 源代码（受 `CODE_RUNNER_MAX_SOURCE_BYTES` 限制，默认 64KB）。
    pub source: String,
}

/// `run_code` 返回的执行结果。
#[derive(Debug, Serialize)]
struct RunResult {
    /// 执行终态：success / error / oom / timeout / unavailable。
    status: &'static str,
    /// 进程退出码（容器未跑完 / 超时 / daemon 不可用时为 null）。
    exit_code: Option<i64>,
    /// 标准输出（已按 output_bytes 上限截断）。
    stdout: String,
    /// 标准错误 / 失败原因描述（已按 output_bytes 上限截断）。
    stderr: String,
    /// 执行耗时（毫秒）。
    duration_ms: u64,
    /// 归一化后的 canonical 语言 key（如 python/node/go/rust/bun）。
    language: String,
}

#[tool_router(router = runner_router, vis = "pub")]
impl crate::mcp::server::YggMcpServer {
    /// 在容器沙箱内执行代码并返回输出。要求 admin 作用域。
    #[tool(
        description = "在 Docker 沙箱内执行代码（支持 python/node/go/rust/bun），返回 stdout/stderr。需要 admin 作用域。"
    )]
    async fn run_code(
        &self,
        Parameters(RunCodeParams { language, source }): Parameters<RunCodeParams>,
        Extension(parts): Extension<http::request::Parts>,
    ) -> Result<CallToolResult, McpError> {
        require_admin(&parts, "run_code")?;

        // 1. 语言白名单（与 validate_exec_request 一致；is_supported_lang 内含归一化）。
        if !is_supported_lang(&language) {
            return Err(McpError::invalid_request(
                "unsupported language: use one of python/node/go/rust/bun (js/rs/ts aliases accepted)",
                None,
            ));
        }

        // 2. 源码大小限制。
        if source.len() > RUNNER_CONFIG.max_source_bytes as usize {
            return Err(McpError::invalid_request(
                format!(
                    "source too large: {} bytes > limit {}",
                    source.len(),
                    RUNNER_CONFIG.max_source_bytes
                ),
                None,
            ));
        }

        let req = ExecRequest {
            language,
            source,
            overrides: None,
        };
        let res = execute_once(&req, None, || {}).await.map_err(|e| match e {
            ExecQueueError::QueueTimeout => McpError::internal_error(
                "code execution failed: container queue timeout: too many concurrent executions",
                None,
            ),
            ExecQueueError::UnsupportedLanguage(lang) => McpError::internal_error(
                format!("code execution failed: language not registered: {lang}"),
                None,
            ),
        })?;

        let status = match res.status {
            ExecStatus::Success => "success",
            ExecStatus::OomKilled => "oom",
            ExecStatus::Timeout => "timeout",
            ExecStatus::Failed if res.stderr.contains("Docker 未运行") => "unavailable",
            _ => "error",
        };
        ok_json(RunResult {
            status,
            exit_code: res.exit_code,
            stdout: res.stdout,
            stderr: res.stderr,
            duration_ms: res.duration_ms,
            language: res.language,
        })
    }
}
