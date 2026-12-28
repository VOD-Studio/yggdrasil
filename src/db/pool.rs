//! PostgreSQL 连接池实现。
//!
//! 使用 deadpool-postgres 管理连接池，
//! 并通过 `std::sync::LazyLock` 在首次访问时延迟初始化全局连接池。
//! `get_conn` 失败时按指数退避 + jitter 重试（见 `retry` 模块），以应对瞬时连接失败。
//!
//! 启动期的重试窗口更长（见 `get_conn_for_startup`），并配合 `main.rs` 的前置校验
//!（`validate_database_url`）让所有启动期致命错误走统一友好的 `exit(1)` 路径。

use std::sync::LazyLock;
use std::time::Duration;

use crate::utils::server::parse_migrate_startup_timeout;
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod, Runtime};
use tokio_postgres::NoTls;

/// 退避基准间隔（首次重试前的等待约为 base，随后翻倍）。
const BASE_BACKOFF: Duration = Duration::from_millis(200);
/// 最大重试次数（不含首次尝试）。
const MAX_RETRIES: u32 = 3;

/// 计算第 `attempt` 次重试（attempt 从 0 开始）前的等待时长：base * 2^attempt + [0, base) jitter。
fn backoff_for(attempt: u32, jitter_ratio: f64) -> Duration {
    debug_assert!((0.0..=1.0).contains(&jitter_ratio));
    let exp = u32::checked_shl(1, attempt).unwrap_or(1 << 30);
    let base_ms = BASE_BACKOFF.as_millis() as u64;
    let core = base_ms.saturating_mul(exp as u64);
    let jitter = (base_ms as f64 * jitter_ratio) as u64;
    Duration::from_millis(core.saturating_add(jitter))
}

const DEFAULT_STATEMENT_TIMEOUT_SECS: u32 = 30;
const MIN_STATEMENT_TIMEOUT_SECS: u32 = 1;
const MAX_STATEMENT_TIMEOUT_SECS: u32 = 3600;

/// 解析并钳位 `STATEMENT_TIMEOUT_SECS` 到 `[1, 3600]` 秒：
/// 避免 `0` 关闭超时保护，或极大值乘以 1000 时发生 `u32` 溢出。
fn parse_statement_timeout_secs(raw: Option<&str>) -> u32 {
    raw.and_then(|s| s.trim().parse::<u32>().ok())
        .map(|secs| secs.clamp(MIN_STATEMENT_TIMEOUT_SECS, MAX_STATEMENT_TIMEOUT_SECS))
        .unwrap_or(DEFAULT_STATEMENT_TIMEOUT_SECS)
}

/// 解析 `DATABASE_URL` 并注入 `statement_timeout`，返回配置好的 `tokio_postgres::Config`。
///
/// 把原本写死在 `DB_POOL` LazyLock 闭包里的逻辑抽出来，便于：
/// - `main.rs` 启动早期做前置校验（`validate_database_url`）；
/// - LazyLock 闭包退化为不可达的防御性代码。
///
/// 返回 `Err(String)` 而非 panic，调用方决定如何向用户报告错误。
pub(crate) fn build_pg_config() -> Result<tokio_postgres::Config, String> {
    let db_url = std::env::var("DATABASE_URL")
        .map_err(|_| "DATABASE_URL environment variable not set".to_string())?;
    let mut pg_cfg = db_url
        .parse::<tokio_postgres::Config>()
        .map_err(|e| format!("Invalid DATABASE_URL format: {e}"))?;

    // statement_timeout：防止单条慢查询（如全表扫搜索）长时间占用连接拖垮池。
    // 默认 30s，可由 STATEMENT_TIMEOUT_SECS 覆盖，钳位在 1..=3600 秒。
    let raw_timeout = std::env::var("STATEMENT_TIMEOUT_SECS").ok();
    let statement_timeout_secs = parse_statement_timeout_secs(raw_timeout.as_deref());
    // 通过 libpq options 传递 GUC；tokio-postgres 在建连时执行。
    pg_cfg.options(format!(
        "-c statement_timeout={}",
        u64::from(statement_timeout_secs) * 1000
    ));

    Ok(pg_cfg)
}

/// 启动早期校验：`DATABASE_URL` 格式合法 + `DB_POOL_SIZE` 为正数。
///
/// 供 `main.rs` 在 `DB_POOL` LazyLock 被触碰之前调用，让 URL 格式错误、池大小非法
/// 这类用户可修复的配置问题走统一友好的 `tracing::error!` + `exit(1)` 路径，
/// 而不是触发 LazyLock 闭包里的 `.expect()` panic。
///
/// 返回 `Err(String)` 时，字符串已是面向用户的错误描述。
pub fn validate_database_url() -> Result<(), String> {
    build_pg_config()?;

    // 同步校验池大小，避免 LazyLock 闭包里 `unwrap_or(20)` 静默吞掉非法值。
    if let Ok(s) = std::env::var("DB_POOL_SIZE") {
        match s.parse::<usize>() {
            Ok(n) if n > 0 => {}
            Ok(_) => return Err("DB_POOL_SIZE is not a positive integer".to_string()),
            Err(e) => return Err(format!("Invalid DB_POOL_SIZE value: {e}")),
        }
    }
    Ok(())
}

/// 全局数据库连接池。
///
/// **不可达的防御性 panic**：`main.rs` 启动时已通过 `validate_database_url()` 前置校验
/// `DATABASE_URL` 格式与 `DB_POOL_SIZE`，因此在真实运行路径上本闭包里的 `.expect()`
/// 永远不会触发。保留 `.expect()` 只是为了满足 `LazyLock` 必须返回 `T`（而非 `Result`）
/// 的类型约束——若这里真的 panic，说明 `validate_database_url` 与本闭包逻辑不一致，
/// 属于代码 bug 而非用户错误。
pub static DB_POOL: LazyLock<Pool> = LazyLock::new(|| {
    // 前置校验已保证配置合法；闭包里直接 expect 以满足 LazyLock 的类型约束。
    let pg_cfg = build_pg_config()
        .expect("DATABASE_URL should have been validated at startup; validate_database_url() was not called");

    // 使用 Fast 回收策略：归还连接时不额外发 SELECT 1 验证，直接复用。
    // Verified 在高并发下会为每次 get() 增加一次往返；Fast 依赖 tokio-postgres
    // 在使用时自然报错，由 get_conn 的重试层兜底。
    let mgr_cfg = ManagerConfig {
        recycling_method: RecyclingMethod::Fast,
    };
    let mgr = Manager::from_config(pg_cfg, NoTls, mgr_cfg);

    Pool::builder(mgr)
        .max_size(
            std::env::var("DB_POOL_SIZE")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(20),
        )
        .wait_timeout(Some(Duration::from_secs(10)))
        .create_timeout(Some(Duration::from_secs(10)))
        .recycle_timeout(Some(Duration::from_secs(5)))
        .runtime(Runtime::Tokio1)
        .build()
        .expect("Failed to create database connection pool")
});

/// 从全局连接池获取一个数据库连接，失败时按指数退避 + jitter 重试。
///
/// 这是**运行期**获取连接的路径：反雪崩导向——快速失败（约 1.6s 后放弃），
/// 让上层限流兜底。**启动期**（迁移）请用 [`get_conn_for_startup`]，它有一个
/// 更长的可配置重试窗口，专为“DB 还没起来”的场景设计。
///
/// 退避策略见 `retry::backoff_for`。仅对 Backend/Postgres 错误（DB 不可达）重试；
/// Timeout（池满）直接返回，让上层限流兜底，避免雪崩。
/// 若所有重试均失败或系统随机源不可用，返回最后一次的 PoolError。
pub async fn get_conn() -> Result<deadpool_postgres::Object, deadpool_postgres::PoolError> {
    use rand::TryRng;

    let mut last_err = None;
    for attempt in 0..=MAX_RETRIES {
        match DB_POOL.get().await {
            Ok(conn) => return Ok(conn),
            Err(e) => {
                // Timeout（池满）不重试：快速失败让上层限流兜底，避免雪崩。
                // Backend/Postgres（DB 不可达）才退避重试。
                let is_timeout = matches!(e, deadpool_postgres::PoolError::Timeout(_));
                last_err = Some(e);
                if !is_timeout && attempt < MAX_RETRIES {
                    let Ok(random_bits) = rand::rngs::SysRng.try_next_u64() else {
                        // 随机源不可用时返回原连接错误，不 panic 或使用固定 jitter。
                        break;
                    };
                    // 与 rand 的 StandardUniform<f64> 一致：53 个随机位映射到 [0, 1)。
                    let jitter = (random_bits >> 11) as f64 * (1.0 / (1u64 << 53) as f64);
                    let delay = backoff_for(attempt, jitter);
                    tracing::warn!(
                        "DB connection attempt {} failed (backend error), retrying in {:?}: {:?}",
                        attempt + 1,
                        delay,
                        last_err.as_ref().unwrap(),
                    );
                    tokio::time::sleep(delay).await;
                } else if is_timeout {
                    // 池满：立即返回，不再 sleep。
                    break;
                }
            }
        }
    }
    Err(last_err.unwrap())
}

/// 启动期专用：在可配置的时间窗口内反复尝试连接数据库，专治“DB 还没起来”。
///
/// 与运行期的 [`get_conn`] 区别：
/// - **没有反雪崩约束**：启动时只有这一个进程在连，不会雪崩，可以放心长重试。
/// - **固定间隔重试**（而非指数退避）：启动场景下 DB 要么起来要么没起来，
///   固定 500ms 轮询比指数退避更可预测，也更贴合 `pg_isready` 式的等待语义。
/// - **以总时长为终止条件**（而非次数）：对运维更直观——"给 DB 30 秒起来"。
///
/// 超时窗口由 `MIGRATE_STARTUP_TIMEOUT_SECS` 控制，默认 30 秒。窗口用尽后返回
/// 最后一次错误，由调用方（`main.rs`）决定如何向用户报告。
///
/// 适用 docker-compose（无 healthcheck）、本机忘启 Postgres 等“DB 起得比 app 慢”的场景。
/// 在启动超时窗口内以 500ms 固定间隔轮询重试异步操作。
async fn retry_until_startup_deadline<T, E, F, Fut>(
    mut op: F,
    mut on_retry: impl FnMut(u32, Duration, &E),
) -> Result<(T, u32), (E, u64)>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let timeout_secs = parse_migrate_startup_timeout();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    let retry_interval = Duration::from_millis(500);
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match op().await {
            Ok(val) => return Ok((val, attempt)),
            Err(e) => {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Err((e, timeout_secs));
                }
                on_retry(attempt, remaining, &e);
                tokio::time::sleep(std::cmp::min(retry_interval, remaining)).await;
            }
        }
    }
}

pub async fn get_conn_for_startup(
) -> Result<deadpool_postgres::Object, deadpool_postgres::PoolError> {
    let (conn, attempt) = retry_until_startup_deadline(
        || DB_POOL.get(),
        |attempt, remaining, e| {
            tracing::warn!(
                "startup DB connection attempt {} failed, ~{}s remaining until giving up: {:?}",
                attempt,
                remaining.as_secs(),
                e,
            );
        },
    )
    .await
    .map_err(|(e, _)| e)?;
    if attempt > 1 {
        tracing::info!("connected to database after {} attempt(s)", attempt);
    }
    Ok(conn)
}

/// 启动期自举：连接 `postgres` 维护库，确保目标数据库存在（不存在则创建）。
///
/// 解决"全新部署没有目标库"的缺口——`get_conn_for_startup` 连的是 `DATABASE_URL`
/// 里指定的目标库，库不存在时只会反复重试到超时退出。本函数在连接池首次被触碰
/// **之前**运行，把 `CREATE DATABASE` 自举逻辑内置进二进制，
/// 让首次启动真正零手动。
///
/// 与 `get_conn_for_startup` 共享同一套语义：
/// - 复用 `MIGRATE_STARTUP_TIMEOUT_SECS` 窗口（默认 30s）应对"DB 起得比 app 慢"；
/// - 固定 500ms 轮询连接 `postgres` 维护库；连上后 `EXISTS` 查询 + `CREATE` 只跑一次。
/// - 目标库已存在是常态，此时仅一次快速往返。
///
/// 返回 `Result<(), String>`（而非 `MigrateError`），与 `validate_database_url` 的
/// 报错风格一致，便于 `main.rs` 走统一的 `tracing::error!` + `exit(1)` 路径。
///
/// 跳过自动创建（返回 `Ok(())`）的安全场景：
/// - 目标库名无法从 URL/用户名推断；
/// - 目标库名不是简单标识符（含 `-`、引号等），避免拼到 `CREATE DATABASE` 后面
///   产生 SQL 注入风险——此时把"库不存在"的错误留给后续正常连接路径去报告。
pub async fn ensure_database() -> Result<(), String> {
    // 1. 推断目标库名：优先 URL 里的 dbname，回退到用户名（Postgres 自身的默认行为）。
    let pg_cfg = build_pg_config()?;
    let db_name = pg_cfg
        .get_dbname()
        .or_else(|| pg_cfg.get_user())
        .map(|s| s.to_string());

    let db_name = match db_name {
        Some(name) => name,
        None => {
            tracing::warn!(
                "could not determine target database name from DATABASE_URL; \
                 skipping auto-create (letting normal connect path surface any error)"
            );
            return Ok(());
        }
    };

    // 2. 标识符安全校验：`CREATE DATABASE` 后面只能跟裸标识符（无法用 $1 参数化），
    //    含特殊字符的库名直接跳过，避免注入。
    if !is_simple_ident(&db_name) {
        tracing::warn!(
            "target database name {:?} is not a simple identifier; \
             skipping auto-create (letting normal connect path surface any error)",
            db_name
        );
        return Ok(());
    }

    // 3. 在启动超时窗口内反复尝试连接 `postgres` 维护库（直接复写独立 Config 的 dbname）。
    let mut admin_cfg = build_pg_config()?;
    admin_cfg.dbname("postgres");
    let ((client, connection), _) = retry_until_startup_deadline(
        || admin_cfg.connect(NoTls),
        |_, remaining, e| {
            tracing::warn!(
                "ensure_database: connect to 'postgres' failed, ~{}s remaining: {}",
                remaining.as_secs(),
                crate::db::format_with_sources(e)
            );
        },
    )
    .await
    .map_err(|(e, timeout_secs)| {
        format!(
            "could not connect to 'postgres' maintenance database within {timeout_secs}s: {}",
            crate::db::format_with_sources(&e)
        )
    })?;
    // 连接的后台驱动任务：出错时仅记录，连接随即作废。
    tokio::spawn(async move {
        if let Err(e) = connection.await {
            tracing::warn!(
                "postgres maintenance connection ended: {}",
                crate::db::format_with_sources(&e)
            );
        }
    });

    // 4. 查询目标库是否已存在。
    let exists: bool = client
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM pg_database WHERE datname = $1)",
            &[&db_name],
        )
        .await
        .map_err(|e| {
            format!(
                "failed to query pg_database: {}",
                crate::db::format_with_sources(&e)
            )
        })?
        .get(0);

    if exists {
        tracing::info!("target database {:?} already exists", db_name);
        return Ok(());
    }

    // 5. 不存在则创建。db_name 已通过 is_simple_ident 校验并加双引号，
    //    并发启动时命中 42P04（DUPLICATE_DATABASE）视作幂等成功。
    tracing::info!("target database {:?} does not exist, creating", db_name);
    let stmt = format!("CREATE DATABASE \"{db_name}\"");
    if let Err(e) = client.batch_execute(&stmt).await {
        if e.code() == Some(&tokio_postgres::error::SqlState::DUPLICATE_DATABASE) {
            tracing::info!("target database {:?} was created concurrently", db_name);
            return Ok(());
        }
        return Err(format!(
            "failed to create database {db_name:?}: {}",
            crate::db::format_with_sources(&e)
        ));
    }
    tracing::info!("created database {:?}", db_name);
    Ok(())
}

/// 判断字符串是否为 PostgreSQL 简单标识符：`^[A-Za-z_][A-Za-z0-9_]*$`。
///
/// 用于在把目标库名拼进 `CREATE DATABASE <name>` 前做安全校验——SQL 里库名无法参数化，
/// 非简单标识符（如 `my-db`、含引号）一律跳过自动创建。
fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_exponentially_without_jitter() {
        // jitter=0 时序列应严格翻倍：200, 400, 800 ms。
        assert_eq!(backoff_for(0, 0.0), Duration::from_millis(200));
        assert_eq!(backoff_for(1, 0.0), Duration::from_millis(400));
        assert_eq!(backoff_for(2, 0.0), Duration::from_millis(800));
    }

    #[test]
    fn backoff_includes_jitter_within_base_range() {
        // jitter_ratio=0.5 时在 core 上叠加 base*0.5 = 100ms。
        assert_eq!(backoff_for(0, 0.5), Duration::from_millis(300));
        assert_eq!(backoff_for(1, 0.5), Duration::from_millis(500));
    }

    #[test]
    fn backoff_clamps_large_attempt() {
        // 超大 attempt 不应 panic，应靠 saturating 保护返回一个大但有界的值。
        let d = backoff_for(40, 0.0);
        assert!(d.as_millis() > 0);
    }

    #[test]
    fn simple_ident_accepts_valid_names() {
        assert!(is_simple_ident("yggdrasil"));
        assert!(is_simple_ident("_ygg"));
        assert!(is_simple_ident("db_1"));
        assert!(is_simple_ident("YggDrasil09"));
    }

    #[test]
    fn statement_timeout_is_clamped_against_zero_and_overflow() {
        assert_eq!(parse_statement_timeout_secs(None), 30);
        assert_eq!(parse_statement_timeout_secs(Some("bad")), 30);
        assert_eq!(parse_statement_timeout_secs(Some("0")), 1);
        assert_eq!(parse_statement_timeout_secs(Some("4294967")), 3600);
        assert_eq!(parse_statement_timeout_secs(Some("4294967295")), 3600);
        assert_eq!(parse_statement_timeout_secs(Some("60")), 60);
    }

    #[test]
    fn simple_ident_rejects_invalid_names() {
        assert!(!is_simple_ident(""));
        assert!(!is_simple_ident("my-db")); // 连字符
        assert!(!is_simple_ident("9db")); // 数字开头
        assert!(!is_simple_ident("db name")); // 空格
        assert!(!is_simple_ident("db\"; --")); // 引号 / 注入
        assert!(!is_simple_ident("db.name")); // 点
    }
}
