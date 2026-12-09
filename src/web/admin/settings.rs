//! 后台设置首屏：复用现有设置加载器，在一条连接内并发读取各分区。

mod fields;
mod system;

use askama::Template;
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::Extension;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::api::{admin_stats, settings};
use crate::components::admin_layout::AdminPage;
use crate::db::pool::get_conn;
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::web::{render, Document};

use self::fields::{Control, Row};
use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Settings);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (site, groups, counts) = tokio::join!(
        settings::get_site_settings(),
        load_groups(),
        admin_stats::load_admin_nav_counts(),
    );
    let [security, upload, cache, page_cache, image, purge, trash, backup, runner, rate] =
        groups.unwrap_or_default();
    render(&SettingsPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Settings, Some(&user), counts.ok()),
        script: static_assets::url(static_assets::ADMIN_SETTINGS_JS),
        sections: [
            Section::new(
                "site",
                "站点",
                "页脚链接、首页开场标语与站点简介，保存后前台立即生效。",
                "site_settings",
                fields::site(),
                payload(site),
                false,
            ),
            Section::new(
                "security",
                "安全",
                "CSRF 可信来源、Cookie 与真实 IP 提取。保存后即时生效。",
                "security_settings",
                fields::security(),
                security,
                false,
            ),
            Section::new(
                "upload",
                "上传",
                "素材上传弹窗同时上传的张数。",
                "upload_settings",
                fields::upload(),
                upload,
                false,
            ),
            Section::new(
                "cache",
                "图片缓存",
                "缩略图与缩放图的磁盘缓存，清理任务每小时扫描一次。",
                "image_cache_settings",
                fields::cache(),
                cache,
                false,
            ),
            Section::new(
                "pagecache",
                "页面缓存",
                "匿名访客的公开页 HTML 缓存在内存里，总量 32 MiB；可选让 CDN 节点一并缓存。",
                "ssr_cache_settings",
                fields::page_cache(),
                page_cache,
                true,
            ),
            Section::new(
                "image",
                "图片处理",
                "上传图片转码为 WebP 的质量与速度，以及解码尺寸上限。",
                "image",
                fields::image(),
                image,
                true,
            ),
            Section::new(
                "assetpurge",
                "素材清理",
                "没有任何引用的图片超过保留天数后自动删除，每天执行一次。",
                "asset_purge_settings",
                fields::purge(),
                purge,
                false,
            ),
            Section::new(
                "trash",
                "回收站",
                "已删除的文章超过保留天数后，由后台任务彻底删除。",
                "trash_settings",
                fields::trash(),
                trash,
                false,
            ),
            Section::new(
                "backup",
                "自动备份",
                "每天定时备份数据库。创建、恢复与删除备份在「系统」页。",
                "backup_settings",
                fields::backup(),
                backup,
                false,
            ),
            Section::new(
                "runner",
                "代码运行器",
                "文章里可运行代码块的沙箱资源限制。",
                "runner_settings",
                fields::runner(),
                runner,
                true,
            ),
            Section::new(
                "ratelimit",
                "接口限流",
                "按 IP 计的令牌桶（MCP 两项按令牌计）：每秒补充的请求数与可以一次用掉的突发上限。",
                "rate_limit_settings",
                fields::rate_limit(),
                rate,
                true,
            ),
            Section::new(
                "system",
                "启动配置",
                "进程启动时读取的环境变量，这里只展示；修改后需重启服务。",
                "",
                Vec::new(),
                None,
                true,
            ),
        ],
        system: system::rows(&settings::read_system_info()),
    })
}

type Settings = Map<String, Value>;

async fn load_groups() -> Option<[Option<Settings>; 10]> {
    use settings::*;
    let client = get_conn().await.ok()?;
    let (security, upload, cache, page_cache, webp, limit, purge, trash, backup, runner, rate) = tokio::join!(
        load_security_settings(&client),
        load_upload_settings(&client),
        load_image_cache_settings(&client),
        load_ssr_cache_settings(&client),
        load_webp_settings(&client),
        load_image_limit_settings(&client),
        load_asset_purge_settings(&client),
        load_trash_settings(&client),
        load_backup_settings(&client),
        load_runner_settings(&client),
        load_rate_limit_settings(&client),
    );
    let image = payload(webp).zip(payload(limit)).map(|(mut webp, limit)| {
        webp.extend(limit);
        webp
    });
    Some([
        payload(security),
        payload(upload),
        payload(cache),
        payload(page_cache),
        image,
        payload(purge),
        payload(trash),
        payload(backup),
        payload(runner),
        payload(rate),
    ])
}

fn payload<T: Serialize, E>(settings: Result<T, E>) -> Option<Settings> {
    let Value::Object(fields) = serde_json::to_value(settings.ok()?).ok()? else {
        return None;
    };
    Some(fields)
}

#[derive(Template)]
#[template(path = "admin/settings/admin_settings.html")]
struct SettingsPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    script: String,
    sections: [Section; 12],
    system: Vec<(&'static str, &'static str, String, &'static str)>,
}

struct Section {
    slug: &'static str,
    label: &'static str,
    description: &'static str,
    endpoint: &'static str,
    rows: Vec<Row>,
    value: Option<Settings>,
    restart: bool,
}

impl Section {
    fn new(
        slug: &'static str,
        label: &'static str,
        description: &'static str,
        endpoint: &'static str,
        rows: Vec<Row>,
        value: Option<Settings>,
        restart: bool,
    ) -> Self {
        Self {
            slug,
            label,
            description,
            endpoint,
            rows,
            value,
            restart,
        }
    }

    fn json(&self) -> String {
        serde_json::to_string(&self.value).unwrap_or_default()
    }

    fn field(&self, key: &str) -> &Value {
        self.value
            .as_ref()
            .and_then(|fields| fields.get(key))
            .unwrap_or(&Value::Null)
    }

    fn text(&self, key: &str) -> &str {
        self.field(key).as_str().unwrap_or_default()
    }

    fn number(&self, key: &str) -> i64 {
        self.field(key).as_i64().unwrap_or_default()
    }

    fn decimal(&self, key: &str) -> f64 {
        self.field(key).as_f64().unwrap_or_default()
    }

    fn toggle(&self, key: &str) -> bool {
        self.field(key).as_bool().unwrap_or(false)
    }

    fn option<'a>(&self, key: &str, options: &'a [(&str, &'a str)]) -> &'a str {
        let value = self.number(key).to_string();
        options
            .iter()
            .find(|(key, _)| *key == value)
            .map_or(options[0].1, |(_, label)| label)
    }
}
