//! 数据库连接模块。
//!
//! 连接池、重试和迁移仅在 `server` feature 下编译；WASM 前端无需数据库占位实现。

/// 展开 `std::error::Error` 的 source 链为 `e: cause: ...`。
///
/// `tokio_postgres::Error` 的 `Display` 仅输出占位串 `db error`，真正的
/// SQLSTATE/约束名在 `source()` 链里的 `DbError` 中。
#[cfg(feature = "server")]
pub fn format_with_sources(e: &dyn std::error::Error) -> String {
    use std::fmt::Write;
    let mut s = e.to_string();
    let mut cur: &dyn std::error::Error = e;
    while let Some(next) = cur.source() {
        // 跳过与外层 Display 相同的占位层，仅在有新信息时追加。
        let next_disp = next.to_string();
        if !next_disp.is_empty() && next_disp != s {
            let _ = write!(s, ": {next_disp}");
        }
        cur = next;
    }
    s
}

#[cfg(feature = "server")]
pub mod pool;

#[cfg(feature = "server")]
pub mod retry;

#[cfg(feature = "server")]
pub mod migrate;

/// 串行使用共享的一次性测试数据库，避免文章夹具清理与上传测试互相干扰。
#[cfg(all(test, feature = "server"))]
pub(crate) static TEST_DATABASE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 全局连接池的连接任务需跨测试存活，不能绑定到单个 #[tokio::test] 的 runtime。
#[cfg(all(test, feature = "server"))]
pub(crate) static TEST_DATABASE_RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
    std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());

/// 串行获取一次性测试库连接、校验库名并执行迁移与可选初始化 SQL。
#[cfg(all(test, feature = "server"))]
pub(crate) async fn fresh_db(
    expected_db: &str,
    seed_sql: &str,
) -> (
    tokio::sync::MutexGuard<'static, ()>,
    deadpool_postgres::Object,
) {
    let guard = TEST_DATABASE_LOCK.lock().await;
    let mut client = pool::get_conn().await.unwrap();
    let db: String = client
        .query_one("SELECT current_database()", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(db, expected_db, "requires isolated test database");
    migrate::run_on_conn(&mut client).await.unwrap();
    if !seed_sql.is_empty() {
        client.batch_execute(seed_sql).await.unwrap();
    }
    (guard, client)
}

/// 等业务请求抵达指定事务持有的锁，再提交夹具中的并发修改。
#[cfg(all(test, feature = "server"))]
pub(crate) async fn wait_for_db_lock(client: &tokio_postgres::Client, blocker: i32) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let blocked: bool = client
                .query_one(
                    "SELECT EXISTS (
                        SELECT FROM pg_stat_activity
                        WHERE datname = current_database() AND wait_event_type = 'Lock'
                          AND $1 = ANY(pg_blocking_pids(pid))
                    )",
                    &[&blocker],
                )
                .await
                .unwrap()
                .get(0);
            if blocked {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("并发请求应等待夹具事务释放锁");
}
