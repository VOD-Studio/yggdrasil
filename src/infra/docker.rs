use futures::StreamExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, OnceCell};
use tokio::time::{timeout, timeout_at, Instant};

use crate::infra::runner_config::{ResourceLimits, RUNNER_CONFIG};
use bollard::container::LogOutput;
use bollard::models::{ContainerCreateBody, ContainerWaitResponse, HostConfig, ResourcesUlimits};
use bollard::query_parameters::{
    AttachContainerOptions, CreateContainerOptions, RemoveContainerOptions, StartContainerOptions,
    WaitContainerOptions,
};
use bollard::Docker;

type CleanupSignal = oneshot::Sender<(String, bool)>;
type ContainerOutput = (Option<i64>, String, String, bool);
type ContainerResult = Result<ContainerOutput, bollard::errors::Error>;

/// 容器退出或被 kill 后读取 attach 剩余日志的上限，兜底 kill 失败等异常。
const LOG_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// SSE 流式通道单次背压等待上限：防止客户端申请 stream 后从不连接 `/api/exec/stream`
/// 导致有界通道满后永久阻塞，进而锁死容器清理与并发信号量。
const STREAM_SEND_TIMEOUT: Duration = Duration::from_secs(1);

/// 取 `wait_container` 退出码（bollard 将非零退出码包在 `DockerContainerWaitError` 中）。
fn wait_exit_code(item: Result<ContainerWaitResponse, bollard::errors::Error>) -> Option<i64> {
    match item {
        Ok(status) => Some(status.status_code),
        Err(bollard::errors::Error::DockerContainerWaitError { code, .. }) => Some(code),
        Err(_) => None,
    }
}

/// 共享 Docker 客户端（延迟连接并通过 `/version` 降级协商 API 版本，避免 bollard 默认 1.57 被旧 daemon 拒绝）。
/// 连接失败不写入 `OnceCell` 以便后续自动重连，socket 缺失转成 `IOError(NotFound)`。
static DOCKER_CLIENT: OnceCell<Docker> = OnceCell::const_new();
static DOCKER_CONNECT_ERROR_LOGGED: AtomicBool = AtomicBool::new(false);

fn daemon_unavailable_error() -> bollard::errors::Error {
    bollard::errors::Error::IOError {
        err: std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Docker daemon 不可用（未安装或未运行）",
        ),
    }
}

/// 连接 Unix socket 并与 daemon 协商兼容的 API 版本。
async fn connect_docker(socket_path: &str) -> Result<Docker, bollard::errors::Error> {
    let docker = Docker::connect_with_unix(socket_path, 120, bollard::API_DEFAULT_VERSION)
        .map_err(|e| {
            if !DOCKER_CONNECT_ERROR_LOGGED.swap(true, Ordering::Relaxed) {
                tracing::error!(
                    error = ?e,
                    socket = %socket_path,
                    "无法连接 Docker daemon，代码运行功能将不可用。\
                     请确认 Docker 已安装并运行，或设置正确的 DOCKER_SOCKET_PATH",
                );
            }
            daemon_unavailable_error()
        })?;

    let negotiated = docker.negotiate_version().await?;
    tracing::debug!(
        api_version = %negotiated.client_version(),
        socket = %socket_path,
        "Docker daemon API 版本协商完成",
    );
    Ok(negotiated)
}

/// 取已协商版本的共享 Docker 客户端；socket 缺失返回 `IOError(NotFound)`（不误判为超时）。
pub async fn get_docker() -> Result<&'static Docker, bollard::errors::Error> {
    DOCKER_CLIENT
        .get_or_try_init(|| connect_docker(&RUNNER_CONFIG.docker_socket_path))
        .await
}

/// 编译型语言跨运行持久化的 Docker named volume 缓存。
#[derive(Clone, Debug, PartialEq)]
pub struct CacheVolume {
    pub name: String,
    pub mount_path: String,
}

pub fn build_host_config(
    limits: &ResourceLimits,
    cache_volume: Option<&CacheVolume>,
) -> HostConfig {
    let mut tmpfs = HashMap::new();
    // mode=1777 兼容 Docker 与 Podman（Podman 不支持 tmpfs uid=1000 选项）。
    tmpfs.insert("/code".to_string(), "size=16m,mode=1777".to_string());
    // /tmp 需 exec：go/rust 把编译产物落在 /tmp 后执行，默认 noexec 会报 EACCES。
    tmpfs.insert("/tmp".to_string(), "size=64m,mode=1777,exec".to_string());
    tmpfs.insert("/run".to_string(), "size=16m,mode=1777".to_string());

    let memory_mb = limits.memory_mb.clamp(16, 65_536);
    let memory = memory_mb
        .checked_mul(1024 * 1024)
        .and_then(|bytes| i64::try_from(bytes).ok())
        .unwrap_or(65_536 * 1024 * 1024);
    let cpu_cores = if limits.cpu_cores.is_finite() {
        limits.cpu_cores.clamp(0.01, 64.0)
    } else {
        1.0
    };
    let cpu_quota = ((cpu_cores * 100_000.0).round() as i64).max(1_000);

    HostConfig {
        cpu_quota: Some(cpu_quota),
        cpu_period: Some(100_000),
        memory: Some(memory),
        memory_swap: Some(memory), // = memory, disable swap
        network_mode: Some(if limits.allow_network {
            "bridge".to_string()
        } else {
            "none".to_string()
        }),
        readonly_rootfs: Some(true),
        tmpfs: Some(tmpfs),
        // named volume binds 不受 readonly_rootfs 影响。
        binds: cache_volume.map(|cv| vec![format!("{}:{}", cv.name, cv.mount_path)]),
        pids_limit: Some(64),
        // 不设 nproc：non-root 下 RLIMIT_NPROC 按 UID 计数会导致初始 exec EAGAIN；已有 pids_limit 兜底。
        ulimits: Some(vec![ResourcesUlimits {
            name: Some("nofile".to_string()),
            soft: Some(64),
            hard: Some(64),
        }]),
        cap_drop: Some(vec!["ALL".to_string()]),
        security_opt: Some(vec!["no-new-privileges".to_string()]),
        auto_remove: Some(false), // must be false to avoid premature removal before getting logs
        ..Default::default()
    }
}

struct ContainerGuard {
    container_id: String,
    docker: Docker,
    cleanup_signal: Option<CleanupSignal>,
}

async fn remove_container_with_retry(docker: Docker, container_id: &str) -> bool {
    let max_attempts = 3u8;
    let mut backoff = Duration::from_millis(200);
    for attempt in 1..=max_attempts {
        let remove_options = Some(RemoveContainerOptions {
            force: true,
            ..Default::default()
        });
        match docker.remove_container(container_id, remove_options).await {
            Ok(()) => return true,
            Err(e) if attempt < max_attempts => {
                tracing::warn!(
                    attempt,
                    max_attempts,
                    "remove_container 失败，稍后重试: {:?}",
                    e
                );
                tokio::time::sleep(backoff).await;
                backoff *= 2;
            }
            Err(e) => {
                tracing::error!(
                    container_id = %container_id,
                    "重试 {} 次后仍无法删除容器，可能泄漏；请手动执行 `docker rm -f {}`: {:?}",
                    max_attempts,
                    container_id,
                    e
                );
                return false;
            }
        }
    }
    false
}

impl Drop for ContainerGuard {
    fn drop(&mut self) {
        let docker = self.docker.clone();
        let container_id = self.container_id.clone();
        let cleanup_signal = self.cleanup_signal.take();
        // 后台重试删除容器以抵抗瞬时故障，仍失败则打 error 日志供运维手动清理。
        tokio::spawn(async move {
            let cleaned = remove_container_with_retry(docker, &container_id).await;
            if let Some(signal) = cleanup_signal {
                let _ = signal.send((container_id, cleaned));
            }
        });
    }
}

/// 流式输出 chunk：run_in_container_stream 边读日志边推送给 SSE handler。
///
/// 序列化后作为 SSE event data；`Done` 同时携带终态信息（退出码 / OOM / 超时 / 耗时）。
#[derive(Clone, Debug)]
pub enum OutputChunk {
    /// 执行阶段：`queued`（等并发槽位）、`preparing`（拉起容器）、`running`（容器已启动）。
    Stage(&'static str),
    /// stdout 块（容器逐块产出）。
    Stdout(String),
    /// stderr 块（容器逐块产出）。
    Stderr(String),
    /// 终态：容器执行结束。exit_code=None 表示拿不到退出码（wait 出错）。
    /// duration_ms = start_container 到 wait 完成的耗时。
    Done {
        exit_code: Option<i64>,
        oom_killed: bool,
        timed_out: bool,
        duration_ms: u64,
        /// 系统级错误消息（执行超时 / 镜像缺失 / daemon 不可达等）。正常执行时为 None；
        /// 由 `execute_once` 的 Err 分支推送，让前端 SSE 能拿到可操作消息，
        /// 而非笼统的「连接异常」。
        error: Option<String>,
    },
}

/// 将单块容器日志按剩余字节配额写入 stdout/stderr 缓冲，并在流式模式下推送 chunk。
///
/// 返回 `true` 表示累计输出已达到 `limit_bytes` 上限。
async fn append_log_chunk(
    chunk: LogOutput,
    stdout_buf: &mut Vec<u8>,
    stderr_buf: &mut Vec<u8>,
    limit_bytes: usize,
    stream_tx: Option<&mpsc::Sender<OutputChunk>>,
    client_disconnected: &mut bool,
) -> bool {
    let remaining = limit_bytes.saturating_sub(stdout_buf.len() + stderr_buf.len());
    if remaining == 0 {
        return true;
    }
    let (buf, message, is_stdout) = match chunk {
        LogOutput::StdOut { message } => (stdout_buf, message, true),
        LogOutput::StdErr { message } => (stderr_buf, message, false),
        _ => return false,
    };
    let to_add = message.len().min(remaining);
    if to_add > 0 {
        let slice = &message[..to_add];
        buf.extend_from_slice(slice);
        if let Some(tx) = stream_tx {
            if !*client_disconnected {
                let text = String::from_utf8_lossy(slice).into_owned();
                let out = if is_stdout {
                    OutputChunk::Stdout(text)
                } else {
                    OutputChunk::Stderr(text)
                };
                if !matches!(timeout(STREAM_SEND_TIMEOUT, tx.send(out)).await, Ok(Ok(()))) {
                    *client_disconnected = true;
                }
            }
        }
    }
    to_add == remaining
}

/// 持续消费 attach 输出流，直至流关闭、出错或累计字节数达到上限。
async fn read_log_stream<S>(
    stream: &mut S,
    stdout_buf: &mut Vec<u8>,
    stderr_buf: &mut Vec<u8>,
    limit_bytes: usize,
    stream_tx: Option<&mpsc::Sender<OutputChunk>>,
    client_disconnected: &mut bool,
) where
    S: futures::Stream<Item = Result<LogOutput, bollard::errors::Error>> + Unpin,
{
    while let Some(item) = stream.next().await {
        match item {
            Ok(chunk) => {
                if append_log_chunk(
                    chunk,
                    stdout_buf,
                    stderr_buf,
                    limit_bytes,
                    stream_tx,
                    client_disconnected,
                )
                .await
                {
                    break;
                }
            }
            Err(e) => {
                tracing::error!("Error reading container log stream: {:?}", e);
                break;
            }
        }
    }
}

pub async fn run_in_container(
    image_name: &str,
    run_cmd: &str,
    source: &str,
    ext: &str,
    limits: ResourceLimits,
    cache_volume: Option<&CacheVolume>,
) -> ContainerResult {
    run_in_container_core(
        image_name,
        run_cmd,
        source,
        ext,
        limits,
        cache_volume,
        None,
        None,
    )
    .await
}

/// 流式执行：边读日志边推 chunk；仅 `Ok` 时推 `Done`，`Err`/超时由调用方补推以保证唯一 `Done`。
pub async fn run_in_container_stream(
    image_name: &str,
    run_cmd: &str,
    source: &str,
    ext: &str,
    limits: ResourceLimits,
    cache_volume: Option<&CacheVolume>,
    tx: mpsc::Sender<OutputChunk>,
) -> ContainerResult {
    run_in_container_core(
        image_name,
        run_cmd,
        source,
        ext,
        limits,
        cache_volume,
        Some(tx),
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_in_container_core(
    image_name: &str,
    run_cmd: &str,
    source: &str,
    ext: &str,
    limits: ResourceLimits,
    cache_volume: Option<&CacheVolume>,
    stream_tx: Option<mpsc::Sender<OutputChunk>>,
    cleanup_signal: Option<CleanupSignal>,
) -> ContainerResult {
    let docker = get_docker().await?;
    let host_config = build_host_config(&limits, cache_volume);

    // 源码注入脚本：通过 stdin 写入 /code/main.<ext> 再 exec 目标命令。
    let setup_cmd = format!("cat > /code/main.{} && exec {}", ext, run_cmd);
    let cmd = vec!["sh".to_string(), "-c".to_string(), setup_cmd];

    let config = ContainerCreateBody {
        image: Some(image_name.to_string()),
        cmd: Some(cmd),
        host_config: Some(host_config),
        attach_stdin: Some(true),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        open_stdin: Some(true),
        stdin_once: Some(true),
        user: Some("1000:1000".to_string()), // non-root user
        working_dir: Some("/code".to_string()),
        ..Default::default()
    };

    let container = docker
        .create_container(None::<CreateContainerOptions>, config)
        .await?;

    let container_id = container.id;
    let _guard = ContainerGuard {
        container_id: container_id.clone(),
        docker: docker.clone(),
        cleanup_signal,
    };

    let attach_res = docker
        .attach_container(
            &container_id,
            Some(AttachContainerOptions {
                stdin: true,
                stdout: true,
                stderr: true,
                stream: true,
                logs: false,
                ..Default::default()
            }),
        )
        .await?;

    let (mut writer, mut stream) = (attach_res.input, attach_res.output);

    docker
        .start_container(&container_id, None::<StartContainerOptions>)
        .await?;
    let tx_ref = stream_tx.as_ref();
    if let Some(tx) = tx_ref {
        let _ = tx.try_send(OutputChunk::Stage("running"));
    }

    // 容器开始执行的时刻，用于计算 duration_ms（start_container 返回即视为起点）。
    let start_time = std::time::Instant::now();
    // 整个执行共享唯一截止时刻，避免日志流先结束后再完整重计一次 timeout_secs。
    let deadline = Instant::now() + Duration::from_secs(limits.timeout_secs);

    // 写入源码到 stdin 后关闭 writer。
    use tokio::io::AsyncWriteExt;
    let write_fut = async {
        let _ = writer.write_all(source.as_bytes()).await;
        let _ = writer.flush().await;
        let _ = writer.shutdown().await;
    };

    if timeout(Duration::from_secs(5), write_fut).await.is_err() {
        return Err(bollard::errors::Error::IOError {
            err: std::io::Error::new(std::io::ErrorKind::TimedOut, "Writing to stdin timed out"),
        });
    }
    drop(writer);

    // 并发等待容器退出与读取 attach 日志流：
    // - 保证流式模式下边产边推，同时避免大输出撑满容器 stdout 管道死锁；
    // - wait 超时或出错则 kill 容器，随后以 LOG_DRAIN_TIMEOUT 有界回收尾部日志；
    // - 日志流先因输出超限结束时，仍带超时等待容器退出并在超时后 kill（防死循环占槽）。
    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    let limit_bytes = limits.output_bytes as usize;
    let mut client_disconnected = false;

    let (exit_code, timed_out) = tokio::select! {
        wait_res = async {
            let mut wait_stream =
                docker.wait_container(&container_id, None::<WaitContainerOptions>);
            timeout_at(deadline, wait_stream.next()).await
        } => {
            let (status, did_timeout) = match wait_res {
                Ok(item) => {
                    let code = item.and_then(wait_exit_code);
                    if code.is_none() {
                        // wait 出错或流提前结束：无法确认容器已退出，kill 以免日志流永不结束。
                        let _ = docker.kill_container(&container_id, None).await;
                    }
                    (code, false)
                }
                Err(_) => {
                    let _ = docker.kill_container(&container_id, None).await;
                    (None, true)
                }
            };
            let drain = read_log_stream(
                &mut stream,
                &mut stdout_buf,
                &mut stderr_buf,
                limit_bytes,
                tx_ref,
                &mut client_disconnected,
            );
            if timeout(LOG_DRAIN_TIMEOUT, drain).await.is_err() {
                tracing::warn!(
                    container_id = %container_id,
                    "容器日志流在等待结束后仍未关闭，放弃读取剩余日志"
                );
            }
            (status, did_timeout)
        }
        _ = read_log_stream(
            &mut stream,
            &mut stdout_buf,
            &mut stderr_buf,
            limit_bytes,
            tx_ref,
            &mut client_disconnected,
        ) => {
            let mut wait_stream = docker.wait_container(&container_id, None::<WaitContainerOptions>);
            match timeout_at(deadline, wait_stream.next()).await {
                Ok(item) => (item.and_then(wait_exit_code), false),
                Err(_) => {
                    let _ = docker.kill_container(&container_id, None).await;
                    let _ = timeout(LOG_DRAIN_TIMEOUT, wait_stream.next()).await;
                    (None, true)
                }
            }
        }
    };

    if timed_out {
        return Err(bollard::errors::Error::IOError {
            err: std::io::Error::new(std::io::ErrorKind::TimedOut, "Execution timed out"),
        });
    }

    // 检查 OOM 状态。
    let inspect = docker.inspect_container(&container_id, None).await;
    let oom_killed = inspect
        .ok()
        .and_then(|info| info.state.and_then(|s| s.oom_killed))
        .unwrap_or(false);

    // 推送终态 chunk（仅流式模式且客户端未断开；有界等待防未读通道死锁）。
    if let Some(tx) = tx_ref {
        if !client_disconnected {
            let duration_ms = start_time.elapsed().as_millis() as u64;
            let _ = timeout(
                STREAM_SEND_TIMEOUT,
                tx.send(OutputChunk::Done {
                    exit_code,
                    oom_killed,
                    timed_out: false,
                    duration_ms,
                    error: None,
                }),
            )
            .await;
        }
    }

    let stdout_len = stdout_buf.len().min(limit_bytes);
    let stderr_len = stderr_buf.len().min(limit_bytes);
    let stdout = String::from_utf8_lossy(&stdout_buf[..stdout_len]).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_buf[..stderr_len]).into_owned();

    Ok((exit_code, stdout, stderr, oom_killed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::runner_config::ResourceLimits;

    fn base_limits() -> ResourceLimits {
        ResourceLimits {
            cpu_cores: 1.0,
            memory_mb: 128,
            timeout_secs: 5,
            output_bytes: 1024,
            allow_network: false,
        }
    }

    #[test]
    fn host_config_enforces_isolation_and_scales_limits() {
        for (cpu_cores, memory_mb, expected_quota) in [(1.5, 256, 150_000), (2.0, 512, 200_000)] {
            let limits = ResourceLimits {
                cpu_cores,
                memory_mb,
                ..base_limits()
            };
            let cfg = build_host_config(&limits, None);
            let expected_mem = (memory_mb * 1024 * 1024) as i64;
            assert_eq!(cfg.cpu_quota, Some(expected_quota));
            assert_eq!(cfg.cpu_period, Some(100_000));
            assert_eq!(cfg.memory, Some(expected_mem));
            assert_eq!(cfg.memory_swap, cfg.memory);
            assert_eq!(cfg.readonly_rootfs, Some(true));
            assert_eq!(cfg.network_mode.as_deref(), Some("none"));
            assert_eq!(cfg.cap_drop.as_deref(), Some(&["ALL".to_string()][..]));
            assert_eq!(
                cfg.security_opt.as_deref(),
                Some(&["no-new-privileges".to_string()][..])
            );
            assert_eq!(cfg.pids_limit, Some(64));
        }

        let limits = base_limits();
        let cfg = build_host_config(&limits, None);
        assert_eq!(cfg.binds, None);

        let ulimits = cfg.ulimits.expect("ulimits must be set");
        assert_eq!(ulimits.len(), 1, "only nofile, no nproc");
        assert_eq!(ulimits[0].name.as_deref(), Some("nofile"));
        assert_eq!((ulimits[0].soft, ulimits[0].hard), (Some(64), Some(64)));

        let tmpfs = cfg.tmpfs.expect("tmpfs must be set");
        assert_eq!(tmpfs.len(), 3);
        assert!(tmpfs["/tmp"].contains("exec"));
        assert!(!tmpfs["/code"].contains("exec"));
        assert!(!tmpfs["/run"].contains("exec"));

        let cache = CacheVolume {
            name: "yggdrasil-gocache".to_string(),
            mount_path: "/go-cache".to_string(),
        };
        assert_eq!(
            build_host_config(&limits, Some(&cache)).binds,
            Some(vec!["yggdrasil-gocache:/go-cache".to_string()])
        );
        let net = ResourceLimits {
            allow_network: true,
            ..limits
        };
        assert_eq!(
            build_host_config(&net, None).network_mode.as_deref(),
            Some("bridge")
        );

        // 极端/异常资源限制不得发生整数回绕或退化为 0（Docker 语义为不限制）。
        let extreme_zero = ResourceLimits {
            cpu_cores: 0.0,
            memory_mb: 0,
            ..base_limits()
        };
        let cfg_zero = build_host_config(&extreme_zero, None);
        assert!(cfg_zero.memory.unwrap() >= 16 * 1024 * 1024);
        assert!(cfg_zero.cpu_quota.unwrap() >= 1_000);

        let extreme_huge = ResourceLimits {
            cpu_cores: f64::NAN,
            memory_mb: u64::MAX,
            ..base_limits()
        };
        let cfg_huge = build_host_config(&extreme_huge, None);
        assert!(cfg_huge.memory.unwrap() > 0);
        assert!(cfg_huge.cpu_quota.unwrap() >= 1_000);
    }

    /// 探测本地 Docker daemon 与镜像是否就绪；缺失时返回 None 供集成测试显式跳过。
    async fn require_alpine() -> Option<&'static Docker> {
        let docker = get_docker().await.ok();
        let ready = match docker {
            Some(d)
                if d.version().await.is_ok()
                    && d.inspect_image(
                        "alpine:latest",
                        None::<bollard::query_parameters::InspectImageOptions>,
                    )
                    .await
                    .is_ok() =>
            {
                Some(d)
            }
            _ => None,
        };
        if ready.is_none() {
            eprintln!("skip: Docker daemon 不可用或缺少 alpine:latest");
        }
        ready
    }

    fn fixture_run<'a>(
        command: &'a str,
        source: &'a str,
        extension: &'a str,
        limits: ResourceLimits,
        stream: Option<mpsc::Sender<OutputChunk>>,
    ) -> (
        impl std::future::Future<Output = ContainerResult> + 'a,
        oneshot::Receiver<(String, bool)>,
    ) {
        let (sender, receiver) = oneshot::channel();
        (
            run_in_container_core(
                "alpine:latest",
                command,
                source,
                extension,
                limits,
                None,
                stream,
                Some(sender),
            ),
            receiver,
        )
    }

    async fn await_fixture_cleanup(done: oneshot::Receiver<(String, bool)>) -> String {
        let (id, cleaned) = timeout(Duration::from_secs(30), done)
            .await
            .expect("测试容器清理超时")
            .expect("测试容器应发出清理结果");
        assert!(cleaned, "测试容器 {id} 未删除");
        id
    }

    async fn run_fixture(
        command: &str,
        source: &str,
        extension: &str,
        limits: ResourceLimits,
        stream: Option<mpsc::Sender<OutputChunk>>,
    ) -> ContainerResult {
        let (run, done) = fixture_run(command, source, extension, limits, stream);
        let result = run.await;
        // 删除由后台任务完成，测试结束前等待，避免运行时退出时取消清理。
        await_fixture_cleanup(done).await;
        result
    }

    fn assert_timed_out<T: std::fmt::Debug>(res: Result<T, bollard::errors::Error>) {
        match res {
            Err(bollard::errors::Error::IOError { err }) => {
                assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
            }
            other => panic!("Expected IOError(TimedOut), got {other:?}"),
        }
    }

    async fn spawn_mock_docker_socket(
        api_version: &'static str,
    ) -> (
        std::path::PathBuf,
        tokio::sync::mpsc::Receiver<String>,
        tokio::task::JoinHandle<()>,
    ) {
        let dir =
            std::env::temp_dir().join(format!("ygg-docker-negotiate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket_path = dir.join("docker.sock");
        let listener = tokio::net::UnixListener::bind(&socket_path).unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let body = format!(r#"{{"ApiVersion":"{api_version}"}}"#);

        let handle = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let _ = tx.send(path).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        (socket_path, rx, handle)
    }

    #[tokio::test]
    async fn connect_docker_negotiates_api_version() {
        let cases = [
            (
                "1.44",
                bollard::ClientVersion {
                    major_version: 1,
                    minor_version: 44,
                },
                Some("/v1.44/version"),
            ),
            ("1.99", *bollard::API_DEFAULT_VERSION, None),
        ];
        for (daemon_ver, expected_ver, follow_up) in cases {
            let (socket_path, mut rx, handle) = spawn_mock_docker_socket(daemon_ver).await;
            let docker = connect_docker(socket_path.to_str().unwrap()).await.unwrap();
            assert_eq!(rx.recv().await.as_deref(), Some("/version"));
            assert_eq!(docker.client_version(), expected_ver);
            if let Some(expected_path) = follow_up {
                let _ = docker.version().await.unwrap();
                assert_eq!(rx.recv().await.as_deref(), Some(expected_path));
            }
            handle.abort();
            let _ = std::fs::remove_dir_all(socket_path.parent().unwrap());
        }
    }

    #[tokio::test]
    async fn connect_docker_missing_socket_reports_daemon_unavailable() {
        let missing =
            std::env::temp_dir().join(format!("ygg-missing-docker-{}.sock", uuid::Uuid::new_v4()));
        match connect_docker(missing.to_str().unwrap()).await.unwrap_err() {
            bollard::errors::Error::IOError { err } => {
                assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
                assert!(err.to_string().contains("Docker daemon 不可用"));
            }
            other => panic!("Expected IOError(NotFound), got {other:?}"),
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn test_run_in_container_success_and_truncation() {
        if require_alpine().await.is_none() {
            return;
        }
        for (output_bytes, expected_stdout) in [(1024, "hello world"), (5, "hello")] {
            let limits = ResourceLimits {
                output_bytes,
                ..base_limits()
            };
            let (exit_code, stdout, stderr, oom_killed) =
                run_fixture("cat /code/main.txt", "hello world", "txt", limits, None)
                    .await
                    .unwrap();
            assert_eq!(exit_code, Some(0));
            assert_eq!(stdout, expected_stdout);
            assert!(stderr.is_empty());
            assert!(!oom_killed);
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn nonzero_exit_code_is_reported_by_both_paths() {
        if require_alpine().await.is_none() {
            return;
        }
        let limits = base_limits();
        let (exit_code, _, stderr, _) = run_fixture(
            "sh /code/main.sh",
            "echo boom >&2; exit 3",
            "sh",
            limits.clone(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(exit_code, Some(3));
        assert_eq!(stderr, "boom\n");

        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let (exit_code, _, _, _) =
            run_fixture("sh /code/main.sh", "exit 3", "sh", limits, Some(tx))
                .await
                .unwrap();
        assert_eq!(exit_code, Some(3));
        let mut done_code = None;
        while let Some(chunk) = rx.recv().await {
            if let OutputChunk::Done { exit_code, .. } = chunk {
                done_code = exit_code;
            }
        }
        assert_eq!(done_code, Some(3));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn test_run_in_container_timeout_both_paths() {
        if require_alpine().await.is_none() {
            return;
        }
        let limits = ResourceLimits {
            timeout_secs: 1,
            ..base_limits()
        };
        assert_timed_out(run_fixture("sleep 10", "", "txt", limits.clone(), None).await);

        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        assert_timed_out(run_fixture("sleep 10", "", "txt", limits, Some(tx)).await);
        // 超时的 Done 由调用方补推；runner 自己推会让 SSE 收到两个 done。
        while let Some(chunk) = rx.recv().await {
            assert!(
                !matches!(chunk, OutputChunk::Done { .. }),
                "runner pushed Done on timeout"
            );
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn test_run_in_container_cancellation() {
        let Some(docker) = require_alpine().await else {
            return;
        };

        let limits = ResourceLimits {
            timeout_secs: 10,
            ..base_limits()
        };
        let (tx, mut rx) = mpsc::channel(64);
        let (run, cleanup_done) = fixture_run("sleep 100", "", "txt", limits, Some(tx));
        // 容器确认启动后取消，覆盖运行过程中的清理。
        let running = async {
            while let Some(chunk) = rx.recv().await {
                if matches!(chunk, OutputChunk::Stage("running")) {
                    return;
                }
            }
            panic!("测试容器应报告启动");
        };
        tokio::select! {
            _ = run => panic!("测试运行应在容器退出前被取消"),
            result = timeout(Duration::from_secs(15), running) => result.expect("测试容器启动超时"),
        }

        let id = await_fixture_cleanup(cleanup_done).await;
        let result = docker.inspect_container(&id, None).await;
        assert!(
            matches!(
                result,
                Err(bollard::errors::Error::DockerResponseServerError {
                    status_code: 404,
                    ..
                })
            ),
            "测试容器 {id} 删除后应返回 404"
        );
    }
}
