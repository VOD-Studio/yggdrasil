// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::SystemInfo;

admin_endpoint! {
    GetSystemInfo, "get_system_info", get_system_info_request(headers);
    /// 读取系统启动配置的只读快照（面板展示用，密钥类仅展示是否已设置）。
    pub async fn get_system_info() -> Result<SystemInfo, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        fn env_parsed<T: std::str::FromStr>(key: &str, default: T) -> T {
            std::env::var(key)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(default)
        }

        let url = std::env::var("DATABASE_URL").unwrap_or_default();
        let database_url_masked = match url.find('@') {
            Some(at_pos) => {
                let scheme_end = url.find("://").unwrap_or(0);
                format!("{}://{}", &url[..scheme_end], &url[at_pos + 1..])
            }
            None => url,
        };

        Ok(SystemInfo {
            database_url_masked,
            rust_log: std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_string()),
            db_pool_size: env_parsed("DB_POOL_SIZE", 20),
            statement_timeout_secs: env_parsed("STATEMENT_TIMEOUT_SECS", 30),
            ssr_cache_secs: crate::utils::server::parse_ssr_cache_secs(),
            compression_algorithms: std::env::var("COMPRESSION_ALGORITHMS").unwrap_or_default(),
            expose_version_headers: crate::utils::server::parse_env_bool(
                "EXPOSE_VERSION_HEADERS",
                true,
            ),
            docker_socket_path: std::env::var("DOCKER_SOCKET_PATH")
                .unwrap_or_else(|_| "/var/run/docker.sock".to_string()),
            mcp_token_enc_key_set: std::env::var("MCP_TOKEN_ENC_KEY")
                .map(|v| !v.is_empty())
                .unwrap_or(false),
            migrate_startup_timeout_secs: env_parsed("MIGRATE_STARTUP_TIMEOUT_SECS", 30),
            sysinfo_sample_secs: env_parsed("SYSINFO_SAMPLE_SECS", 0.5),
            log_viewer_level: std::env::var("LOG_VIEWER_LEVEL")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "info".to_string()),
            backup_import_max_mb: crate::api::database::backup::import_max_bytes() / (1024 * 1024),
            previous_public_dir: std::env::var("YGG_PREVIOUS_PUBLIC_DIR").unwrap_or_default(),
        })
    }
}
