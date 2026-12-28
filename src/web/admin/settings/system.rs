/// 脱敏数据库连接串中的用户名和密码：在 authority 段内取最后一个 `@`，
/// 避免密码中包含 `@` 时把后半段密码泄露到后台配置页。
fn mask_database_url(db_url: &str) -> String {
    let Some(scheme_end) = db_url.find("://") else {
        return db_url.to_string();
    };
    let after_scheme = &db_url[scheme_end + 3..];
    let authority_len = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_len];
    match authority.rfind('@') {
        Some(at_rel) => {
            let host_and_rest = &after_scheme[at_rel + 1..];
            format!("{}://{host_and_rest}", &db_url[..scheme_end])
        }
        None => db_url.to_string(),
    }
}

/// 读取启动期环境变量并生成「启动配置」只读表格行：名称、环境变量、当前值与说明。
pub(super) fn rows() -> Vec<(&'static str, &'static str, String, &'static str)> {
    fn env_str(key: &str, default: &str) -> String {
        std::env::var(key).unwrap_or_else(|_| default.to_string())
    }
    fn env_parsed<T: std::str::FromStr>(key: &str, default: T) -> T {
        std::env::var(key)
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(default)
    }

    let db_url = std::env::var("DATABASE_URL").unwrap_or_default();
    let database_url_masked = mask_database_url(&db_url);
    let compression = std::env::var("COMPRESSION_ALGORITHMS").unwrap_or_default();
    let expose_version = crate::utils::server::parse_env_bool("EXPOSE_VERSION_HEADERS", true);
    let enc_key_set = std::env::var("MCP_TOKEN_ENC_KEY").is_ok_and(|v| !v.is_empty());
    let log_viewer_level = std::env::var("LOG_VIEWER_LEVEL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "info".to_string());
    let backup_import_max_mb = crate::api::database::backup::import_max_bytes() / (1024 * 1024);
    let previous_public_dir = std::env::var("YGG_PREVIOUS_PUBLIC_DIR").unwrap_or_default();

    vec![
        (
            "数据库连接",
            "DATABASE_URL",
            database_url_masked,
            "启动时必需",
        ),
        (
            "日志级别",
            "RUST_LOG",
            env_str("RUST_LOG", "info"),
            "tracing 过滤器",
        ),
        (
            "连接池大小",
            "DB_POOL_SIZE",
            env_parsed("DB_POOL_SIZE", 20u32).to_string(),
            "deadpool 连接池",
        ),
        (
            "查询超时",
            "STATEMENT_TIMEOUT_SECS",
            format!("{} 秒", env_parsed("STATEMENT_TIMEOUT_SECS", 30u64)),
            "写进连接池选项",
        ),
        (
            "SSR 缓存时长",
            "SSR_CACHE_SECS",
            format!("{} 秒", crate::utils::server::parse_ssr_cache_secs()),
            "增量渲染缓存",
        ),
        (
            "响应压缩",
            "COMPRESSION_ALGORITHMS",
            if compression.is_empty() {
                "关闭".into()
            } else {
                compression
            },
            "压缩层启动时构建",
        ),
        (
            "版本响应头",
            "EXPOSE_VERSION_HEADERS",
            if expose_version { "开启" } else { "关闭" }.into(),
            "中间件启动时挂载",
        ),
        (
            "Docker Socket",
            "DOCKER_SOCKET_PATH",
            env_str("DOCKER_SOCKET_PATH", "/var/run/docker.sock"),
            "代码运行器连接 Docker",
        ),
        (
            "MCP 加密主密钥",
            "MCP_TOKEN_ENC_KEY",
            if enc_key_set {
                "已设置"
            } else {
                "未设置"
            }
            .into(),
            "轮换会使旧令牌无法解密",
        ),
        (
            "启动迁移超时",
            "MIGRATE_STARTUP_TIMEOUT_SECS",
            format!("{} 秒", env_parsed("MIGRATE_STARTUP_TIMEOUT_SECS", 30u64)),
            "只在启动期间生效",
        ),
        (
            "系统采样间隔",
            "SYSINFO_SAMPLE_SECS",
            format!("{} 秒", env_parsed("SYSINFO_SAMPLE_SECS", 0.5f64)),
            "采样循环启动时读取",
        ),
        (
            "日志查看器级别",
            "LOG_VIEWER_LEVEL",
            log_viewer_level,
            "/admin/logs 入库级别，独立于 RUST_LOG",
        ),
        (
            "备份导入上限",
            "BACKUP_IMPORT_MAX_MB",
            format!("{backup_import_max_mb} MB"),
            "反代 body 上限需同步放大",
        ),
        (
            "旧发布资源目录",
            "YGG_PREVIOUS_PUBLIC_DIR",
            if previous_public_dir.is_empty() {
                "未设置".into()
            } else {
                previous_public_dir
            },
            "滚动发布时保留旧 hash 资源",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::mask_database_url;

    #[test]
    fn mask_database_url_hides_passwords_containing_at_sign() {
        assert_eq!(
            mask_database_url("postgres://user:p@ss@word@db.internal:5432/ygg?opt=a@b"),
            "postgres://db.internal:5432/ygg?opt=a@b"
        );
        assert_eq!(
            mask_database_url("postgres://db.internal:5432/ygg?opt=a@b"),
            "postgres://db.internal:5432/ygg?opt=a@b"
        );
    }
}
