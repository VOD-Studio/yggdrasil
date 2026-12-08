//! 代码执行入口：提交普通或流式任务，以及查询执行结果。
//!
//! StartExec 流程：速率限制 → 语言白名单 → 源码大小校验 → 入队（DashMap）
//! → spawn 后台 task（信号量限并发 + clamp_limits + run_in_container）。
//! 返回 task_id 供前端轮询。GetExecResult 读取任务条目。
//!
//! 错误脱敏：匿名可见错误（不支持的语言、超限、限流）返回中文消息；系统内部
//! 异常（容器拉起失败等）记服务端日志，对前端返回统一「系统暂时不可用」。
//!
//! Axum 注册公开端点，尚未迁移的客户端继续使用原有请求与响应协议。

#![allow(clippy::unused_unit, deprecated)]

use crate::api::error::ApiError;
#[cfg(not(feature = "server"))]
use leptos::prelude::*;

// 共享数据类型在函数签名中出现，双目标可见，不 gate。
use crate::api::code_runner::{ExecRequest, ExecTask};
// ExecResult/ExecStatus 仅在 server function body（被宏剥离到 WASM 之外）内使用。
#[cfg(feature = "server")]
use crate::api::code_runner::{ExecResult, ExecStatus};

// server-only 辅助模块与依赖：仅在 server function body（被宏剥离到 WASM 之外）内使用。
#[cfg(feature = "server")]
use crate::api::auth::require_admin_from_headers;
#[cfg(feature = "server")]
use crate::api::code_runner::languages::{is_supported_lang, normalize_lang, LANGUAGES};
#[cfg(feature = "server")]
use crate::api::code_runner::progress::{
    gc_old_tasks, insert_task, update_task_result, update_task_stage, StreamEntry, EXEC_STREAMS,
    EXEC_TASKS,
};
#[cfg(feature = "server")]
use crate::api::rate_limit::{check_code_exec_limit, get_client_ip};
#[cfg(feature = "server")]
use crate::infra::docker::{run_in_container, run_in_container_stream, OutputChunk};
#[cfg(feature = "server")]
use crate::infra::runner_config::{clamp_limits, RUNNER_CONFIG};
#[cfg(feature = "server")]
use http::HeaderMap;
#[cfg(feature = "server")]
use std::sync::{Arc, LazyLock};
#[cfg(feature = "server")]
use std::time::Duration;
#[cfg(feature = "server")]
use tokio::sync::Semaphore;

/// 并发容器控制信号量，限制同时在跑的容器数量（`CODE_RUNNER_MAX_CONCURRENT`）。
#[cfg(feature = "server")]
pub static RUNNER_SEMAPHORE: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(RUNNER_CONFIG.max_concurrent)));

/// 公共校验逻辑：速率限制 + 语言白名单 + 源码大小。
///
/// [`start_exec`]（轮询路径）与 [`start_exec_stream`]（SSE 路径）共用，
/// 保证两条路径的准入约束完全一致。admin 跳过速率限制。
#[cfg(feature = "server")]
fn validate_exec_request(req: &ExecRequest) -> Result<(), ApiError> {
    // 1. 语言白名单
    if !is_supported_lang(&req.language) {
        return Err(ApiError::BadRequest("不支持该执行语言".to_string()));
    }

    // 2. 源码大小限制
    if req.source.len() > RUNNER_CONFIG.max_source_bytes as usize {
        return Err(ApiError::BadRequest("源代码过大".to_string()));
    }

    Ok(())
}

/// 速率限制检查（admin 放行）。
#[cfg(feature = "server")]
async fn check_rate_limit_for_user(headers: Option<&HeaderMap>) -> Result<(), ApiError> {
    let is_admin = match headers {
        Some(headers) => require_admin_from_headers(headers).await.is_ok(),
        None => false,
    };
    if !is_admin {
        let ip = match headers {
            Some(headers) => get_client_ip(headers).await,
            None => "unknown".to_string(),
        };
        if let Err(msg) = check_code_exec_limit(&ip) {
            return Err(ApiError::BadRequest(msg));
        }
    }
    Ok(())
}

/// 排队或语言查表阶段的前置失败（尚未进入容器执行）。
#[cfg(feature = "server")]
pub(crate) enum ExecQueueError {
    QueueTimeout,
    UnsupportedLanguage(String),
}

/// 单次容器代码执行核心：语言归一化 → 信号量排队 → `clamp_limits` → 容器运行 → 结果分类。
///
/// 供 web 后台任务（[`spawn_exec_task`]，轮询与 SSE）和 MCP `run_code` 共用：
/// - `stream_tx = None` 走 [`run_in_container`]，`Some(tx)` 走 [`run_in_container_stream`] 并推送阶段与异常 `Done`；
/// - `on_acquired` 在拿到并发槽后立即触发（供 web 端更新 `EXEC_TASKS` 阶段）。
#[cfg(feature = "server")]
pub(crate) async fn execute_once(
    req: &ExecRequest,
    stream_tx: Option<tokio::sync::mpsc::Sender<OutputChunk>>,
    on_acquired: impl FnOnce(),
) -> Result<ExecResult, ExecQueueError> {
    // 归一化为 canonical key（js→node / ts→bun / rs→rust），确保 LANGUAGES.get 命中、
    // ExecResult.language 回显 canonical（与 markdown 渲染期的 data-lang 一致）。
    let lang_key = normalize_lang(&req.language);
    let lang_def = LANGUAGES
        .get(&lang_key)
        .ok_or_else(|| ExecQueueError::UnsupportedLanguage(lang_key.clone()))?;

    let sem = &*RUNNER_SEMAPHORE;
    // 流式路径把阶段推给前端；channel 有缓冲，SSE 连上前的阶段不会丢。
    let report = |stage: &'static str| {
        if let Some(tx) = &stream_tx {
            let _ = tx.try_send(OutputChunk::Stage(stage));
        }
    };
    if sem.available_permits() == 0 {
        report("queued");
    }

    // 排队等待可用容器槽
    let ticket = match tokio::time::timeout(
        Duration::from_secs(RUNNER_CONFIG.queue_timeout_secs),
        sem.acquire(),
    )
    .await
    {
        Ok(Ok(t)) => t,
        _ => {
            // 流式路径同样要给出终态，否则前端只看到连接断开。
            if let Some(tx) = &stream_tx {
                let _ = tx.try_send(OutputChunk::Done {
                    exit_code: None,
                    oom_killed: false,
                    timed_out: false,
                    duration_ms: 0,
                    error: Some("系统繁忙，排队超时".to_string()),
                });
            }
            return Err(ExecQueueError::QueueTimeout);
        }
    };

    on_acquired();
    report("preparing");

    // 资源限制合并与钳制
    let base_limits = req
        .overrides
        .clone()
        .unwrap_or_else(|| lang_def.default_limits.clone());
    let final_limits = clamp_limits(base_limits, lang_def.allow_network);

    let start_time = chrono::Utc::now();
    // 唯一的行为分叉：流式路径逐 chunk 推 SSE，非流式仅落终态 buffer。
    let stream_suffix = if stream_tx.is_some() { " (stream)" } else { "" };
    let res = match &stream_tx {
        Some(tx) => {
            run_in_container_stream(
                &lang_def.image,
                &lang_def.run_cmd,
                &req.source,
                &lang_def.extension,
                final_limits,
                lang_def.cache_volume.as_ref(),
                tx.clone(),
            )
            .await
        }
        None => {
            run_in_container(
                &lang_def.image,
                &lang_def.run_cmd,
                &req.source,
                &lang_def.extension,
                final_limits,
                lang_def.cache_volume.as_ref(),
            )
            .await
        }
    };
    let duration_ms = (chrono::Utc::now() - start_time).num_milliseconds().max(0) as u64;

    drop(ticket); // 显式释放信号量

    Ok(match res {
        Ok((exit_code, stdout, stderr, oom_killed)) => {
            let status = if oom_killed {
                ExecStatus::OomKilled
            } else if exit_code == Some(0) {
                ExecStatus::Success
            } else {
                ExecStatus::Error
            };
            ExecResult {
                status,
                stdout,
                stderr,
                exit_code,
                duration_ms,
                language: lang_key,
            }
        }
        Err(e) => {
            // 系统内部异常脱敏：日志记完整 error，前端只见分类后的可操作消息。
            tracing::error!(error = ?e, "container execution failed{}", stream_suffix);
            let (status, stderr_msg) = classify_runner_error(&e, &lang_def.image);

            // 流式路径：run_in_container_stream 返回 Err 时（执行超时、镜像缺失、
            // daemon 不可达等）从不推 Done chunk，这里补推唯一一个带 error 的 Done，
            // 否则 SSE 流静默关闭，前端只能显示笼统的「连接异常」。
            if let Some(tx) = &stream_tx {
                let _ = tx
                    .send(OutputChunk::Done {
                        exit_code: None,
                        oom_killed: false,
                        timed_out: status == ExecStatus::Timeout,
                        duration_ms,
                        error: Some(stderr_msg.clone()),
                    })
                    .await;
            }

            ExecResult {
                status,
                stdout: String::new(),
                stderr: stderr_msg,
                exit_code: None,
                duration_ms,
                language: lang_key,
            }
        }
    })
}

/// 后台执行容器任务：调用 [`execute_once`] 并将阶段与终态写回 `EXEC_TASKS`。
#[cfg(feature = "server")]
fn spawn_exec_task(
    task_id: String,
    req: ExecRequest,
    stream_tx: Option<tokio::sync::mpsc::Sender<OutputChunk>>,
) {
    tokio::spawn(async move {
        let tid = task_id.clone();
        match execute_once(&req, stream_tx, move || {
            update_task_stage(&tid, ExecStatus::Running, "启动容器");
        })
        .await
        {
            Ok(exec_res) => {
                let status = exec_res.status.clone();
                update_task_result(&task_id, status, exec_res);
            }
            Err(ExecQueueError::QueueTimeout) => {
                update_task_stage(&task_id, ExecStatus::Failed, "系统繁忙，排队超时");
            }
            Err(ExecQueueError::UnsupportedLanguage(_)) => {
                // 理论不可达：入口已校验白名单；防御性兜底。
                update_task_stage(&task_id, ExecStatus::Failed, "语言未注册");
            }
        }
    });
}

/// 把容器执行错误分类为前端可读的状态与脱敏消息。
///
/// 超时须按变体 + `ErrorKind::TimedOut` 判定（`io::Error` 的 Display 不含 kind 名）。
#[cfg(feature = "server")]
fn classify_runner_error(e: &bollard::errors::Error, image: &str) -> (ExecStatus, String) {
    // 超时必须按变体 + kind 判定：io::Error 的 Display 不含 kind 名。
    if let bollard::errors::Error::IOError { err } = e {
        if err.kind() == std::io::ErrorKind::TimedOut {
            return (ExecStatus::Timeout, "执行超时".to_string());
        }
    }

    let s = e.to_string();
    if s.contains("No such image") {
        (
            ExecStatus::Failed,
            format!("运行器镜像未构建：{image}。请在宿主执行：bash docker/build-runners.sh"),
        )
    } else if s.contains("Docker daemon 不可用") {
        (
            ExecStatus::Failed,
            "Docker 未运行或 socket 未挂载，代码运行不可用".to_string(),
        )
    } else {
        (ExecStatus::Failed, "系统暂时不可用".to_string())
    }
}

/// 提交一次代码执行请求。
///
/// 同步校验通过后立即返回 task_id，容器在后台执行；结果通过
/// [`get_exec_result`] 轮询查询。语言不支持 / 源码过大 / 触发限流时同步返回错误。
///
/// admin 角色跳过速率限制（便于作者在沙箱调试），但仍受并发槽、
/// 资源钳制与源码大小校验约束。
#[cfg_attr(not(feature = "server"), server(StartExec, endpoint = "start_exec", input = leptos::server_fn::codec::Json))]
pub async fn start_exec(req: ExecRequest) -> Result<String, ApiError> {
    let headers = crate::request_ctx::request_headers();
    start_exec_request(headers.as_ref(), req).await
}

#[cfg(feature = "server")]
pub(crate) async fn start_exec_request(
    headers: Option<&HeaderMap>,
    req: ExecRequest,
) -> Result<String, ApiError> {
    check_rate_limit_for_user(headers).await?;
    validate_exec_request(&req)?;

    // 生成任务 ID 并入队
    let task_id = uuid::Uuid::new_v4().to_string();
    insert_task(task_id.clone());

    // 顺手回收过期任务（同时清 EXEC_TASKS 和 EXEC_STREAMS）
    gc_old_tasks();

    // 后台执行：信号量限并发 → clamp_limits → run_in_container
    // （spawn 逻辑见 spawn_exec_task；stream_tx=None 走非流式 runner）
    spawn_exec_task(task_id.clone(), req, None);

    Ok(task_id)
}

/// 提交一次流式代码执行请求。
///
/// 校验链与 [`start_exec`] 完全一致（速率限制 + 白名单 + 大小），返回 task_id。
/// 前端拿到 task_id 后用 EventSource 连 `GET /api/exec/stream?task_id=X`，
/// SSE handler 从 `EXEC_STREAMS` 取走 receiver 做流式输出。
///
/// 后台 spawn 与 `start_exec` 并行写两处：
/// - `run_in_container_stream` 推 chunk 到 SSE（流式路径）
/// - `update_task_result` 写 `EXEC_TASKS`（轮询兜底路径，SSE 不可用或 Tiptap 编辑器用）
#[cfg_attr(not(feature = "server"), server(StartExecStream, endpoint = "start_exec_stream", input = leptos::server_fn::codec::Json))]
pub async fn start_exec_stream(req: ExecRequest) -> Result<String, ApiError> {
    let headers = crate::request_ctx::request_headers();
    start_exec_stream_request(headers.as_ref(), req).await
}

#[cfg(feature = "server")]
pub(crate) async fn start_exec_stream_request(
    headers: Option<&HeaderMap>,
    req: ExecRequest,
) -> Result<String, ApiError> {
    check_rate_limit_for_user(headers).await?;
    validate_exec_request(&req)?;

    let task_id = uuid::Uuid::new_v4().to_string();
    // EXEC_TASKS 给轮询兜底路径（get_exec_result / Tiptap 编辑器 run-code 闭包）。
    insert_task(task_id.clone());

    // EXEC_STREAMS 给 SSE 流式路径：创建 channel，rx 存表等前端取，tx 进后台 task。
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    EXEC_STREAMS.insert(
        task_id.clone(),
        StreamEntry {
            rx,
            created_at: chrono::Utc::now(),
        },
    );

    gc_old_tasks();

    // 公共 spawn 逻辑见 spawn_exec_task；stream_tx=Some(tx) 走 run_in_container_stream。
    spawn_exec_task(task_id.clone(), req, Some(tx));

    Ok(task_id)
}

/// 查询任务执行结果（前端轮询）。
#[cfg_attr(not(feature = "server"), server(GetExecResult, endpoint = "get_exec_result", input = leptos::server_fn::codec::Json))]
pub async fn get_exec_result(task_id: String) -> Result<ExecTask, ApiError> {
    if let Some(task) = EXEC_TASKS.get(&task_id) {
        Ok(task.clone())
    } else {
        Err(ApiError::NotFound("找不到指定的任务".to_string()))
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    fn req(language: &str, source: &str) -> ExecRequest {
        ExecRequest {
            language: language.to_string(),
            source: source.to_string(),
            overrides: None,
        }
    }

    #[test]
    fn validate_exec_request_language_and_size_rules() {
        for lang in [
            "python",
            "node",
            "go",
            "rust",
            "bun",
            "js",
            "javascript",
            "rs",
            "ts",
            "typescript",
            "Python",
            "  RUST  ",
            "Go",
            "python\n",
            "\tpython\t",
        ] {
            assert!(
                validate_exec_request(&req(lang, "x")).is_ok(),
                "{lang:?} 应被支持"
            );
        }
        assert!(validate_exec_request(&req("python", "")).is_ok());

        for bad_lang in [
            "c",
            "bash",
            "python2",
            "",
            "python; rm -rf /",
            "python node",
            "python$(whoami)",
        ] {
            assert!(
                validate_exec_request(&req(bad_lang, "x")).is_err(),
                "{bad_lang:?} 应被拒绝"
            );
        }

        let max = RUNNER_CONFIG.max_source_bytes as usize;
        assert!(validate_exec_request(&req("python", &"a".repeat(max))).is_ok());
        assert!(matches!(
            validate_exec_request(&req("python", &"a".repeat(max + 1))),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn classify_runner_error_image_missing() {
        // issue #20 的核心场景：404 + "No such image" 应给出可操作的构建指引，
        // 而非笼统的「系统暂时不可用」。
        let e = bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            message: "No such image: yggdrasil-runner-python:latest".to_string(),
        };
        let (status, stderr) = classify_runner_error(&e, "yggdrasil-runner-python:latest");
        assert_eq!(status, ExecStatus::Failed);
        assert_eq!(
            stderr,
            "运行器镜像未构建：yggdrasil-runner-python:latest。请在宿主执行：bash docker/build-runners.sh"
        );
    }

    #[test]
    fn classify_runner_error_daemon_unavailable() {
        // get_docker() 在 socket 缺失时构造的 IOError（NotFound）。
        let e = bollard::errors::Error::IOError {
            err: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Docker daemon 不可用（未安装或未运行）",
            ),
        };
        let (status, stderr) = classify_runner_error(&e, "yggdrasil-runner-python:latest");
        assert_eq!(status, ExecStatus::Failed);
        assert_eq!(stderr, "Docker 未运行或 socket 未挂载，代码运行不可用");
    }

    #[test]
    fn classify_runner_error_timeout() {
        // docker.rs 超时路径：IOError { kind: TimedOut }。
        // 注意：io::Error Display 只渲染自定义消息 "Execution timed out"，
        // 不含 kind 名 "TimedOut"——锁定按变体 + kind 判定（而非字符串匹配）。
        let e = bollard::errors::Error::IOError {
            err: std::io::Error::new(std::io::ErrorKind::TimedOut, "Execution timed out"),
        };
        let (status, stderr) = classify_runner_error(&e, "yggdrasil-runner-python:latest");
        assert_eq!(status, ExecStatus::Timeout);
        assert_eq!(stderr, "执行超时");
    }

    #[test]
    fn classify_runner_error_generic_fallback() {
        // 其它服务端错误（如 500）兜底为「系统暂时不可用」。
        let e = bollard::errors::Error::DockerResponseServerError {
            status_code: 500,
            message: "boom".to_string(),
        };
        let (status, stderr) = classify_runner_error(&e, "yggdrasil-runner-python:latest");
        assert_eq!(status, ExecStatus::Failed);
        assert_eq!(stderr, "系统暂时不可用");
    }
}
