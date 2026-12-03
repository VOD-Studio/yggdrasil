//! 接口限流分区：各限流桶（含 MCP 令牌桶）的每秒请求数与突发上限、日限额与回收间隔。
//!
//! 写入数据库，下次启动生效（限流桶在首次请求时从启动配置构建）。

use leptos::prelude::*;

use super::kit::{use_section, NumberRow, SettingRow, SettingsCard};
use super::SettingsSection;
use crate::api::error::ApiError;
use crate::api::settings::{get_rate_limit_settings, update_rate_limit_settings};
use crate::components::forms::NumberInput;
use crate::models::settings::RateLimitSettings;

async fn save(d: RateLimitSettings) -> Result<RateLimitSettings, ApiError> {
    update_rate_limit_settings(
        d.strict_per_sec,
        d.strict_burst,
        d.upload_per_sec,
        d.upload_burst,
        d.image_per_sec,
        d.image_burst,
        d.comment_per_sec,
        d.comment_burst,
        d.comment_upload_per_sec,
        d.comment_upload_burst,
        d.comment_upload_daily,
        d.code_exec_per_sec,
        d.code_exec_burst,
        d.code_exec_daily,
        d.unknown_per_sec,
        d.unknown_burst,
        d.mcp_per_sec,
        d.mcp_burst,
        d.mcp_upload_per_sec,
        d.mcp_upload_burst,
        d.gc_interval_secs,
    )
    .await
}

type LimitField = (
    fn(&RateLimitSettings) -> u32,
    fn(&mut RateLimitSettings, u32),
);

type Bucket = (&'static str, &'static str, LimitField, LimitField);

macro_rules! bucket {
    ($label:literal, $key:literal, $rate:ident, $burst:ident) => {
        (
            $label,
            $key,
            (|s| s.$rate, |s, v| s.$rate = v),
            (|s| s.$burst, |s, v| s.$burst = v),
        )
    };
}

const BUCKETS: [Bucket; 9] = [
    bucket!("登录与注册", "strict", strict_per_sec, strict_burst),
    bucket!("图片上传", "upload", upload_per_sec, upload_burst),
    bucket!("图片访问", "image", image_per_sec, image_burst),
    bucket!("发表评论", "comment", comment_per_sec, comment_burst),
    bucket!(
        "评论传图",
        "comment-upload",
        comment_upload_per_sec,
        comment_upload_burst
    ),
    bucket!("运行代码", "code-exec", code_exec_per_sec, code_exec_burst),
    bucket!("无法识别 IP", "unknown", unknown_per_sec, unknown_burst),
    bucket!("MCP 请求", "mcp", mcp_per_sec, mcp_burst),
    bucket!(
        "MCP 传图",
        "mcp-upload",
        mcp_upload_per_sec,
        mcp_upload_burst
    ),
];

/// 接口限流分区组件。
#[component]
pub fn RateLimitSection() -> impl IntoView {
    let st = use_section(SettingsSection::RateLimit, get_rate_limit_settings, save);
    view! {
        <SettingsCard
            state=st.card()
            description="按 IP 计的令牌桶（MCP 两项按令牌计）：每秒补充的请求数与可以一次用掉的突发上限。"
        >
            {BUCKETS
                .into_iter()
                .map(|(label, key, rate, burst)| {
                    view! {
                        <SettingRow label=label>
                            <div class="settings-pair">
                                {[("rate", "次/秒", rate), ("burst", "突发", burst)]
                                    .into_iter()
                                    .map(|(suffix, unit, (get, set))| view! {
                                        <NumberInput
                                            id=format!("rl-{key}-{suffix}")
                                            value=st.field(move |d| i64::from(get(d)))
                                            min=1
                                            max=10_000
                                            unit=unit
                                            onchange=move |v: i64| st.edit(|d| set(d, v as u32))
                                        />
                                    })
                                    .collect_view()}
                            </div>
                        </SettingRow>
                    }
                })
                .collect_view()}
            <NumberRow
                label="评论传图日限额"
                id="rl-comment-upload-daily"
                value=st.field(|d| i64::from(d.comment_upload_daily))
                min=1
                max=100_000
                unit="次/天"
                hint="评论区允许匿名传图，日限额是防止磁盘被占满的关键防线。"
                onchange=move |v: i64| st.edit(|d| d.comment_upload_daily = v as u32)
            />
            <NumberRow
                label="运行代码日限额"
                id="rl-code-exec-daily"
                value=st.field(|d| i64::from(d.code_exec_daily))
                min=1
                max=100_000
                unit="次/天"
                onchange=move |v: i64| st.edit(|d| d.code_exec_daily = v as u32)
            />
            <NumberRow
                label="回收间隔"
                id="rl-gc"
                value=st.field(|d| i64::from(d.gc_interval_secs))
                min=10
                max=86_400
                step=60
                unit="秒"
                hint="定期清掉不活跃 IP 的限流桶，释放内存。"
                onchange=move |v: i64| st.edit(|d| d.gc_interval_secs = v as u32)
            />
        </SettingsCard>
    }
}
