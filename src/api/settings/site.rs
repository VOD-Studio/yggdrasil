// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::SiteSettings;
#[cfg(not(feature = "server"))]
use leptos::prelude::*;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

#[cfg(feature = "server")]
const SITE_KEYS: [&str; 5] = [
    "site_github_url",
    "site_home_title",
    "site_home_subtitle",
    "site_home_intro",
    "site_description",
];

/// 读取站点公开配置（公开接口，先查 moka 缓存，未命中查库回填）。
#[cfg_attr(not(feature = "server"), server(GetSiteSettings, endpoint = "get_site_settings", input = leptos::server_fn::codec::Json))]
pub async fn get_site_settings() -> Result<SiteSettings, ApiError> {
    let (cache_gen, cached) = crate::cache::get_site_settings().await;
    if let Some(cached) = cached {
        return Ok(cached);
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;
    let mut values = super::load_setting_values(&client, &SITE_KEYS).await?;
    let take = |values: &mut std::collections::HashMap<String, String>, key: &str| {
        values.remove(key).unwrap_or_default()
    };
    let settings = SiteSettings {
        github_url: take(&mut values, "site_github_url"),
        home_title: take(&mut values, "site_home_title"),
        home_subtitle: take(&mut values, "site_home_subtitle"),
        home_intro: take(&mut values, "site_home_intro"),
        site_description: take(&mut values, "site_description"),
    };
    crate::cache::set_site_settings(cache_gen, settings.clone()).await;
    Ok(settings)
}

/// 友链页「交换友链」展示的本站信息。
#[cfg(feature = "server")]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SiteCard {
    pub name: String,
    /// 站点地址（APP_BASE_URL）；未配置时为空，前台不显示地址与订阅。
    pub url: String,
    pub description: String,
}

#[cfg(feature = "server")]
impl SiteCard {
    pub(crate) fn from_settings(settings: &SiteSettings, base_url: &str) -> Self {
        Self {
            name: "Yggdrasil".to_string(),
            url: base_url.trim().trim_end_matches('/').to_string(),
            description: settings.description().to_string(),
        }
    }

    /// RSS 订阅地址。
    pub fn feed_url(&self) -> String {
        format!("{}/feed.xml", self.url)
    }
}

/// 读取友链交换信息：站名、站点地址与简介（公开接口）。
#[cfg(feature = "server")]
pub async fn get_site_card() -> Result<SiteCard, ApiError> {
    let settings = get_site_settings().await?;
    let security = crate::api::settings::runtime_security_settings().await;
    Ok(SiteCard::from_settings(&settings, &security.app_base_url))
}

admin_endpoint! {
    UpdateSiteSettings, "update_site_settings", update_site_settings_request(headers);
    /// 更新站点公开配置（仅 admin，写入前规范化并原子落库，写后失效站点与 SSR 缓存）。
    pub async fn update_site_settings(settings: SiteSettings) -> Result<SiteSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let settings = settings.normalized();

        let client = get_conn().await.map_err(AppError::db_conn)?;
        super::upsert_settings(
            &**client,
            &[
                ("site_github_url", settings.github_url.clone()),
                ("site_home_title", settings.home_title.clone()),
                ("site_home_subtitle", settings.home_subtitle.clone()),
                ("site_home_intro", settings.home_intro.clone()),
                ("site_description", settings.site_description.clone()),
            ],
        )
        .await?;

        crate::tasks::cache_sync::sync_after_write(&client).await;
        tracing::info!("Site settings updated: github_url={}", settings.github_url);
        Ok(settings)
    }
}
