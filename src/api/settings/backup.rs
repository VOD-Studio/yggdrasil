// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::BackupSettingsView;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::settings::{self as m, BackupSettings, LastBackupRun};

/// 从 settings 表读取自动备份配置（缺键回退默认值）。
#[cfg(feature = "server")]
pub(crate) async fn load_backup_settings(
    client: &tokio_postgres::Client,
) -> Result<BackupSettings, AppError> {
    let values = super::load_setting_values(
        client,
        &[
            "backup_auto_enabled",
            "backup_time_utc",
            "backup_retention_count",
            "backup_include_uploads",
        ],
    )
    .await?;

    Ok(BackupSettings {
        auto_enabled: super::read_parsed(
            &values,
            "backup_auto_enabled",
            m::DEFAULT_BACKUP_AUTO_ENABLED,
        ),
        time_utc: values
            .get("backup_time_utc")
            .map(|v| BackupSettings::normalize_time_utc(v))
            .unwrap_or_else(|| m::DEFAULT_BACKUP_TIME_UTC.to_string()),
        retention_count: super::read_clamped(
            &values,
            "backup_retention_count",
            m::DEFAULT_BACKUP_RETENTION_COUNT,
            BackupSettings::clamp_retention,
        ),
        include_uploads: super::read_parsed(
            &values,
            "backup_include_uploads",
            m::DEFAULT_BACKUP_INCLUDE_UPLOADS,
        ),
    })
}

/// 读取最近一次自动备份结果（未执行过 → None）。
#[cfg(feature = "server")]
async fn load_last_backup_run(
    client: &tokio_postgres::Client,
) -> Result<Option<LastBackupRun>, AppError> {
    let values = super::load_setting_values(
        client,
        &[
            "backup_last_run_at",
            "backup_last_run_ok",
            "backup_last_run_file",
            "backup_last_run_error",
        ],
    )
    .await?;
    let get = |k: &str| values.get(k).filter(|v| !v.is_empty()).cloned();
    let (Some(at), Some(ok)) = (get("backup_last_run_at"), get("backup_last_run_ok")) else {
        return Ok(None);
    };
    Ok(Some(LastBackupRun {
        at,
        ok: ok.parse().unwrap_or(false),
        file: get("backup_last_run_file"),
        error: get("backup_last_run_error"),
    }))
}

/// 落库最近一次自动备份结果（调度任务执行后调用；空串表示 None）。
#[cfg(feature = "server")]
pub(crate) async fn save_last_backup_run(
    client: &tokio_postgres::Client,
    run: &LastBackupRun,
) -> Result<(), AppError> {
    super::upsert_settings(
        client,
        &[
            ("backup_last_run_at", run.at.clone()),
            ("backup_last_run_ok", run.ok.to_string()),
            ("backup_last_run_file", run.file.clone().unwrap_or_default()),
            (
                "backup_last_run_error",
                run.error.clone().unwrap_or_default(),
            ),
        ],
    )
    .await
}

/// 启动时用 `BACKUP_*` 环境变量播种自动备份配置（仅键缺失时插入）。
#[cfg(feature = "server")]
pub(crate) async fn seed_backup_settings_from_env(
    client: &tokio_postgres::Client,
) -> Result<(), AppError> {
    let mut seeds = Vec::new();
    super::push_env_bool(&mut seeds, "BACKUP_AUTO_ENABLED", "backup_auto_enabled");
    if let Ok(v) = std::env::var("BACKUP_TIME_UTC") {
        if BackupSettings::is_valid_time_utc(&v) {
            seeds.push(("backup_time_utc", BackupSettings::normalize_time_utc(&v)));
        } else {
            tracing::warn!("BACKUP_TIME_UTC={v:?} 非法（期望 HH:MM，UTC），跳过");
        }
    }
    super::push_env_parsed::<i32>(
        &mut seeds,
        "BACKUP_RETENTION_COUNT",
        "backup_retention_count",
        BackupSettings::clamp_retention,
        "整数",
    );
    super::push_env_bool(
        &mut seeds,
        "BACKUP_INCLUDE_UPLOADS",
        "backup_include_uploads",
    );
    super::insert_env_seeds(client, seeds).await
}

/// 组装面板视图：设置 + 上次结果 + 下次执行时间。
#[cfg(feature = "server")]
async fn load_backup_settings_view(
    client: &tokio_postgres::Client,
) -> Result<BackupSettingsView, AppError> {
    let settings = load_backup_settings(client).await?;
    let last_run = load_last_backup_run(client).await?;
    let next_run_at = settings
        .auto_enabled
        .then(|| settings.next_run_after(chrono::Utc::now()))
        .flatten()
        .map(|dt| dt.to_rfc3339());
    Ok(BackupSettingsView {
        settings,
        last_run,
        next_run_at,
    })
}

admin_endpoint! {
    GetBackupSettings, "get_backup_settings", get_backup_settings_request(headers);
    /// 读取自动备份配置（面板用）。
    pub async fn get_backup_settings() -> Result<BackupSettingsView, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        Ok(load_backup_settings_view(&client).await?)
    }
}

admin_endpoint! {
    UpdateBackupSettings, "update_backup_settings", update_backup_settings_request(headers);
    /// 更新自动备份配置，写入后立即唤醒调度任务重排。
    pub async fn update_backup_settings(
        auto_enabled: bool,
        time_utc: String,
        retention_count: i32,
        include_uploads: bool,
    ) -> Result<BackupSettingsView, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let time_utc = BackupSettings::normalize_time_utc(&time_utc);
        let retention_count = BackupSettings::clamp_retention(retention_count);

        let client = get_conn().await.map_err(AppError::db_conn)?;
        super::upsert_settings(
            &**client,
            &[
                ("backup_auto_enabled", auto_enabled.to_string()),
                ("backup_time_utc", time_utc.clone()),
                ("backup_retention_count", retention_count.to_string()),
                ("backup_include_uploads", include_uploads.to_string()),
            ],
        )
        .await?;
        tracing::info!(
            "Backup settings updated: auto_enabled={auto_enabled}, time_utc={time_utc}, \
             retention={retention_count}, include_uploads={include_uploads}"
        );
        crate::tasks::backup::notify_settings_changed();
        Ok(load_backup_settings_view(&client).await?)
    }
}
