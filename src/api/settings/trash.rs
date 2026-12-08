// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::TrashSettings;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::settings as m;

/// Web 与 MCP 共用的回收站配置读取；缺失或非法值回退默认值。
#[cfg(feature = "server")]
pub(crate) async fn load_trash_settings(
    client: &tokio_postgres::Client,
) -> Result<TrashSettings, AppError> {
    let values = super::load_setting_values(
        client,
        &["trash_auto_purge_enabled", "trash_retention_days"],
    )
    .await?;

    Ok(TrashSettings {
        auto_purge_enabled: super::read_parsed(
            &values,
            "trash_auto_purge_enabled",
            m::DEFAULT_AUTO_PURGE_ENABLED,
        ),
        retention_days: super::read_clamped(
            &values,
            "trash_retention_days",
            m::DEFAULT_RETENTION_DAYS,
            TrashSettings::clamp_retention,
        ),
    })
}

/// Web 与 MCP 共用的配置写入；保留天数统一钳制后写入并返回。
#[cfg(feature = "server")]
pub(crate) async fn save_trash_settings(
    client: &tokio_postgres::Client,
    auto_purge_enabled: bool,
    retention_days: i32,
) -> Result<TrashSettings, AppError> {
    let retention_days = TrashSettings::clamp_retention(retention_days);
    super::upsert_settings(
        client,
        &[
            ("trash_auto_purge_enabled", auto_purge_enabled.to_string()),
            ("trash_retention_days", retention_days.to_string()),
        ],
    )
    .await?;

    Ok(TrashSettings {
        auto_purge_enabled,
        retention_days,
    })
}

admin_endpoint! {
    GetTrashSettings, "get_trash_settings", get_trash_settings_request(headers);
    /// 读取回收站配置。
    pub async fn get_trash_settings() -> Result<TrashSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        Ok(load_trash_settings(&client).await?)
    }
}

admin_endpoint! {
    UpdateTrashSettings, "update_trash_settings", update_trash_settings_request(headers);
    /// 更新回收站配置（retention_days 会被 clamp 到合法范围后写入）。
    pub async fn update_trash_settings(
        auto_purge_enabled: bool,
        retention_days: i32,
    ) -> Result<TrashSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let settings = save_trash_settings(&client, auto_purge_enabled, retention_days).await?;
        tracing::info!(
            "Trash settings updated: auto_purge={}, retention_days={}",
            settings.auto_purge_enabled,
            settings.retention_days
        );
        Ok(settings)
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires DATABASE_URL; uses only a connection-local temporary table"]
    async fn trash_settings_database_roundtrip() {
        let url =
            std::env::var("DATABASE_URL").expect("set DATABASE_URL to run this database test");
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        let connection = tokio::spawn(connection);
        client
            .batch_execute(
                "CREATE TEMP TABLE settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
                )",
            )
            .await
            .unwrap();

        assert_eq!(
            load_trash_settings(&client).await.unwrap(),
            TrashSettings::default()
        );
        client
            .batch_execute(
                "INSERT INTO settings (key, value) VALUES
                    ('trash_auto_purge_enabled', 'invalid'),
                    ('trash_retention_days', 'invalid')",
            )
            .await
            .unwrap();
        assert_eq!(
            load_trash_settings(&client).await.unwrap(),
            TrashSettings::default()
        );

        for (enabled, input_days, expected_days) in [(true, -5, 1), (false, 366, 365), (true, 7, 7)]
        {
            let expected = TrashSettings {
                auto_purge_enabled: enabled,
                retention_days: expected_days,
            };
            assert_eq!(
                save_trash_settings(&client, enabled, input_days)
                    .await
                    .unwrap(),
                expected
            );
            assert_eq!(load_trash_settings(&client).await.unwrap(), expected);
            let stored: String = client
                .query_one(
                    "SELECT value FROM settings WHERE key = 'trash_retention_days'",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            assert_eq!(stored, expected_days.to_string());
        }

        for (stored, expected_days) in [("-5", 1), ("366", 365)] {
            client
                .execute(
                    "UPDATE settings SET value = $1 WHERE key = 'trash_retention_days'",
                    &[&stored],
                )
                .await
                .unwrap();
            assert_eq!(
                load_trash_settings(&client).await.unwrap().retention_days,
                expected_days
            );
        }

        client
            .batch_execute("ALTER TABLE pg_temp.settings RENAME COLUMN value TO invalid_value")
            .await
            .unwrap();
        assert!(matches!(
            load_trash_settings(&client).await,
            Err(AppError::Query(_))
        ));
        assert!(matches!(
            save_trash_settings(&client, true, 30).await,
            Err(AppError::Query(_))
        ));
        drop(client);
        connection.await.unwrap().unwrap();
    }
}
