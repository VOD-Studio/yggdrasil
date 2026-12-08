// 与 posts 模块一致：Leptos `#[server]` 宏触发 deprecated/unit/too_many_arguments 提示。
#![allow(clippy::unused_unit, deprecated, clippy::too_many_arguments)]

use crate::api::error::ApiError;
use crate::models::settings::RunnerSettings;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::settings as m;

#[cfg(feature = "server")]
fn parse_allow_network(value: &str) -> bool {
    let value = value.to_lowercase();
    value == "true" || value == "1" || value == "yes"
}

#[cfg(feature = "server")]
macro_rules! runner_numeric_ops {
    ($(($field:ident : $ty:ty, $db:literal, $env:literal, $def:expr, $clamp:path, $exp:literal)),+ $(,)?) => {
        /// 启动时用 `CODE_RUNNER_*` 环境变量播种代码运行器配置。
        pub(crate) async fn seed_runner_settings_from_env(
            client: &tokio_postgres::Client,
        ) -> Result<(), AppError> {
            let mut seeds = Vec::new();
            if let Ok(v) = std::env::var("CODE_RUNNER_ALLOW_NETWORK") {
                seeds.push(("runner_allow_network", parse_allow_network(&v).to_string()));
            }
            $( super::push_env_parsed::<$ty>(&mut seeds, $env, $db, $clamp, $exp); )+
            if let Ok(v) = std::env::var("CODE_RUNNER_LANGUAGES") {
                if let Some(norm) = RunnerSettings::normalize_languages(&v) {
                    seeds.push(("runner_languages", norm));
                }
            }
            super::insert_env_seeds(client, seeds).await
        }

        /// 从 settings 表读取代码运行器配置（缺键回退默认值）。
        pub(crate) async fn load_runner_settings(
            client: &tokio_postgres::Client,
        ) -> Result<RunnerSettings, AppError> {
            let values = super::load_setting_values(
                client,
                &["runner_allow_network", $( $db, )+ "runner_languages"],
            )
            .await?;
            Ok(RunnerSettings {
                allow_network: super::read_parsed(
                    &values,
                    "runner_allow_network",
                    m::DEFAULT_RUNNER_ALLOW_NETWORK,
                ),
                $( $field: super::read_clamped(&values, $db, $def, $clamp), )+
                languages: values
                    .get("runner_languages")
                    .and_then(|v| RunnerSettings::normalize_languages(v)),
            })
        }

        async fn save_runner_settings(
            client: &tokio_postgres::Client,
            allow_network: bool,
            $( $field: $ty, )+
            languages: Option<String>,
        ) -> Result<RunnerSettings, AppError> {
            $( let $field = $clamp($field); )+
            let languages = languages.and_then(|s| RunnerSettings::normalize_languages(&s));
            super::upsert_settings(
                client,
                &[
                    ("runner_allow_network", allow_network.to_string()),
                    $( ($db, $field.to_string()), )+
                    ("runner_languages", languages.clone().unwrap_or_default()),
                ],
            )
            .await?;
            Ok(RunnerSettings {
                allow_network,
                $( $field, )+
                languages,
            })
        }
    };
}

#[cfg(feature = "server")]
runner_numeric_ops! {
    (max_concurrent: u32, "runner_max_concurrent", "CODE_RUNNER_MAX_CONCURRENT", m::DEFAULT_RUNNER_MAX_CONCURRENT, RunnerSettings::clamp_max_concurrent, "正整数"),
    (max_cpu_cores: f64, "runner_max_cpu_cores", "CODE_RUNNER_MAX_CPU_CORES", m::DEFAULT_RUNNER_MAX_CPU_CORES, RunnerSettings::clamp_max_cpu_cores, "浮点数"),
    (max_memory_mb: u32, "runner_max_memory_mb", "CODE_RUNNER_MAX_MEMORY_MB", m::DEFAULT_RUNNER_MAX_MEMORY_MB, RunnerSettings::clamp_max_memory_mb, "正整数"),
    (max_timeout_secs: u32, "runner_max_timeout_secs", "CODE_RUNNER_MAX_TIMEOUT_SECS", m::DEFAULT_RUNNER_MAX_TIMEOUT_SECS, RunnerSettings::clamp_max_timeout_secs, "正整数"),
    (max_output_bytes: u64, "runner_max_output_bytes", "CODE_RUNNER_MAX_OUTPUT_BYTES", m::DEFAULT_RUNNER_MAX_OUTPUT_BYTES, RunnerSettings::clamp_max_output_bytes, "正整数"),
    (max_source_bytes: u64, "runner_max_source_bytes", "CODE_RUNNER_MAX_SOURCE_BYTES", m::DEFAULT_RUNNER_MAX_SOURCE_BYTES, RunnerSettings::clamp_max_source_bytes, "正整数"),
    (queue_timeout_secs: u32, "runner_queue_timeout_secs", "CODE_RUNNER_QUEUE_TIMEOUT_SECS", m::DEFAULT_RUNNER_QUEUE_TIMEOUT_SECS, RunnerSettings::clamp_queue_timeout_secs, "正整数"),
    (task_ttl_secs: u32, "runner_task_ttl_secs", "CODE_RUNNER_TASK_TTL_SECS", m::DEFAULT_RUNNER_TASK_TTL_SECS, RunnerSettings::clamp_task_ttl_secs, "正整数"),
}

admin_endpoint! {
    GetRunnerSettings, "get_runner_settings", get_runner_settings_request(headers);
    /// 读取代码运行器配置（面板用）。
    pub async fn get_runner_settings() -> Result<RunnerSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        Ok(load_runner_settings(&client).await?)
    }
}

admin_endpoint! {
    UpdateRunnerSettings, "update_runner_settings", update_runner_settings_request(headers);
    /// 更新代码运行器配置（修改后需重启进程生效）。
    #[allow(clippy::too_many_arguments)]
    pub async fn update_runner_settings(
        allow_network: bool,
        max_concurrent: u32,
        max_cpu_cores: f64,
        max_memory_mb: u32,
        max_timeout_secs: u32,
        max_output_bytes: u64,
        max_source_bytes: u64,
        queue_timeout_secs: u32,
        task_ttl_secs: u32,
        languages: Option<String>,
    ) -> Result<RunnerSettings, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let settings = save_runner_settings(
            &client,
            allow_network,
            max_concurrent,
            max_cpu_cores,
            max_memory_mb,
            max_timeout_secs,
            max_output_bytes,
            max_source_bytes,
            queue_timeout_secs,
            task_ttl_secs,
            languages,
        )
        .await?;
        tracing::info!("Runner settings updated (需重启生效): {:?}", settings);
        Ok(settings)
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::parse_allow_network;

    #[test]
    fn allow_network_env_requires_explicit_opt_in() {
        for value in ["true", "TRUE", "True", "1", "yes", "YES", "Yes"] {
            assert!(parse_allow_network(value), "{value:?}");
        }
        for value in ["false", "0", "no", "", "maybe", "on", " true "] {
            assert!(!parse_allow_network(value), "{value:?}");
        }
    }
}
