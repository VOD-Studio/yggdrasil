// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::SecuritySettings;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::settings as m;

/// 启动时用 `APP_BASE_URL` / `COOKIE_SECURE` / `TRUSTED_PROXY_COUNT` /
/// `MAX_SESSIONS_PER_USER` 环境变量播种安全配置（仅键缺失时插入）。
#[cfg(feature = "server")]
pub(crate) async fn seed_security_settings_from_env(
    client: &tokio_postgres::Client,
) -> Result<(), AppError> {
    let mut seeds = Vec::new();
    if let Ok(v) = std::env::var("APP_BASE_URL") {
        match SecuritySettings::parse_app_base_url(&v) {
            Some(url) if !url.is_empty() => seeds.push(("security_app_base_url", url)),
            Some(_) => {}
            None => tracing::warn!(
                "APP_BASE_URL={v:?} 非法（期望 http(s)://主机[:端口]，如 https://example.com），跳过"
            ),
        }
    }
    super::push_env_bool(&mut seeds, "COOKIE_SECURE", "security_cookie_secure");
    super::push_env_parsed::<u32>(
        &mut seeds,
        "TRUSTED_PROXY_COUNT",
        "security_trusted_proxy_count",
        SecuritySettings::clamp_trusted_proxy_count,
        "非负整数",
    );
    super::push_env_parsed::<u32>(
        &mut seeds,
        "MAX_SESSIONS_PER_USER",
        "security_max_sessions_per_user",
        SecuritySettings::clamp_max_sessions,
        "正整数",
    );
    super::insert_env_seeds(client, seeds).await
}

/// 从 settings 表读取安全配置（缺键回退默认值）。
#[cfg(feature = "server")]
pub(crate) async fn load_security_settings(
    client: &tokio_postgres::Client,
) -> Result<SecuritySettings, AppError> {
    let values = super::load_setting_values(
        client,
        &[
            "security_app_base_url",
            "security_cookie_secure",
            "security_trusted_proxy_count",
            "security_max_sessions_per_user",
        ],
    )
    .await?;

    // 不合法的旧值按未配置处理，避免拒绝全部写请求（含登录）。
    let app_base_url = values
        .get("security_app_base_url")
        .map(|v| {
            SecuritySettings::parse_app_base_url(v).unwrap_or_else(|| {
                tracing::warn!("站点地址 {v:?} 不合法（缺少 http:// 或 https://），按未配置处理");
                String::new()
            })
        })
        .unwrap_or_default();

    Ok(SecuritySettings {
        app_base_url,
        cookie_secure: super::read_parsed(
            &values,
            "security_cookie_secure",
            m::DEFAULT_COOKIE_SECURE,
        ),
        trusted_proxy_count: super::read_clamped(
            &values,
            "security_trusted_proxy_count",
            m::DEFAULT_TRUSTED_PROXY_COUNT,
            SecuritySettings::clamp_trusted_proxy_count,
        ),
        max_sessions_per_user: super::read_clamped(
            &values,
            "security_max_sessions_per_user",
            m::DEFAULT_MAX_SESSIONS_PER_USER,
            SecuritySettings::clamp_max_sessions,
        ),
    })
}

/// 运行时读取安全配置：先查 moka 缓存，未命中查 DB 并回填，全失败回退默认值。
#[cfg(feature = "server")]
pub(crate) async fn runtime_security_settings() -> SecuritySettings {
    super::runtime_cached_settings(
        "安全",
        crate::cache::get_security_settings,
        crate::cache::set_security_settings,
        |client| Box::pin(load_security_settings(client)),
    )
    .await
}

admin_endpoint! {
    GetSecuritySettings, "get_security_settings", get_security_settings_request(headers);
    /// 读取安全配置（面板用）。
    pub async fn get_security_settings() -> Result<SecuritySettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let cache_gen = crate::cache::security_settings_generation();
        let s = load_security_settings(&client).await?;
        crate::cache::set_security_settings(cache_gen, s.clone()).await;
        Ok(s)
    }
}

admin_endpoint! {
    UpdateSecuritySettings, "update_security_settings", update_security_settings_request(headers);
    /// 更新安全配置，写入后失效缓存并同步跨节点状态。
    pub async fn update_security_settings(
        app_base_url: String,
        cookie_secure: bool,
        trusted_proxy_count: u32,
        max_sessions_per_user: u32,
    ) -> Result<SecuritySettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        let app_base_url = SecuritySettings::parse_app_base_url(&app_base_url).ok_or_else(|| {
            AppError::BadRequest(
                "站点地址需以 http:// 或 https:// 开头，例如 https://example.com；留空则按请求主机校验"
                    .to_string(),
            )
        })?;
        let trusted_proxy_count = SecuritySettings::clamp_trusted_proxy_count(trusted_proxy_count);
        let max_sessions_per_user = SecuritySettings::clamp_max_sessions(max_sessions_per_user);

        let client = get_conn().await.map_err(AppError::db_conn)?;
        super::upsert_settings(
            &**client,
            &[
                ("security_app_base_url", app_base_url.clone()),
                ("security_cookie_secure", cookie_secure.to_string()),
                (
                    "security_trusted_proxy_count",
                    trusted_proxy_count.to_string(),
                ),
                (
                    "security_max_sessions_per_user",
                    max_sessions_per_user.to_string(),
                ),
            ],
        )
        .await?;

        crate::tasks::cache_sync::sync_after_write(&client).await;
        let settings = SecuritySettings {
            app_base_url,
            cookie_secure,
            trusted_proxy_count,
            max_sessions_per_user,
        };
        tracing::info!("Security settings updated: {:?}", settings);
        Ok(settings)
    }
}
