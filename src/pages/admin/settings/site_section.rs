//! 站点分区：页脚 GitHub 链接、首页标语与站点简介。
//!
//! 写入后服务端失效 moka 缓存与全部公开页 SSR 缓存，前台下次访问立即生效。

use leptos::prelude::*;

use super::kit::{use_section, SettingRow, SettingsCard, TextRow};
use super::SettingsSection;
use crate::api::settings::{get_site_settings, update_site_settings};
use crate::components::forms::FormInput;
use crate::models::settings::{
    DEFAULT_HOME_INTRO, DEFAULT_HOME_SUBTITLE, DEFAULT_HOME_TITLE, DEFAULT_SITE_DESCRIPTION,
};

/// 站点分区组件。
#[component]
pub fn SiteSection() -> impl IntoView {
    let st = use_section(
        SettingsSection::Site,
        get_site_settings,
        update_site_settings,
    );
    view! {
        <SettingsCard
            state=st.card()
            description="页脚链接、首页开场标语与站点简介，保存后前台立即生效。"
        >
            <SettingRow
                label="GitHub 链接"
                html_for="site-github-url"
                hint="页脚右侧的 GitHub 图标，留空则不展示。可省略 https:// 前缀，保存时自动补全。"
            >
                <FormInput
                    id="site-github-url"
                    class="field settings-mono"
                    placeholder="github.com/你的用户名"
                    value=st.field(|d| d.github_url.clone())
                    oninput=move |v: String| st.edit(|d| d.github_url = v)
                />
            </SettingRow>
            <TextRow
                label="标语第一行"
                id="site-home-title"
                maxlength=40
                placeholder=DEFAULT_HOME_TITLE
                value=st.field(|d| d.home_title.clone())
                oninput=move |v: String| st.edit(|d| d.home_title = v)
            />
            <TextRow
                label="标语第二行"
                id="site-home-subtitle"
                hint="首页开场的两行标题，第二行为浅色。标题留空时使用默认文案；只填第一行则只显示一行。"
                maxlength=40
                placeholder=DEFAULT_HOME_SUBTITLE
                value=st.field(|d| d.home_subtitle.clone())
                oninput=move |v: String| st.edit(|d| d.home_subtitle = v)
            />
            <TextRow
                label="首页简介"
                id="site-home-intro"
                hint="最多 200 字，换行会合并为空格。"
                maxlength=200
                placeholder=DEFAULT_HOME_INTRO
                value=st.field(|d| d.home_intro.clone())
                oninput=move |v: String| st.edit(|d| d.home_intro = v)
            />
            <TextRow
                label="站点简介"
                id="site-description"
                hint="一句话介绍本站，显示在友链页的「交换友链」信息里。"
                maxlength=200
                placeholder=DEFAULT_SITE_DESCRIPTION
                value=st.field(|d| d.site_description.clone())
                oninput=move |v: String| st.edit(|d| d.site_description = v)
            />
        </SettingsCard>
    }
}
