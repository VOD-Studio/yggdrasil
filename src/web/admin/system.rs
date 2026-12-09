//! 后台系统状态、备份、查询与数据导出。

pub(super) mod sql;
mod status;

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::api::admin_stats;
use crate::components::admin_layout::AdminPage;
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::web::{render, Document};

use super::{auth_error, AdminShell};
use status::{database_status, server_status, StatusView};

const TABS: [(&str, &str); 5] = [
    ("server_status", "服务器"),
    ("db_status", "数据库"),
    ("backup", "备份"),
    ("sql_console", "SQL 控制台"),
    ("export", "导出"),
];

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::System);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (counts, status) = tokio::join!(admin_stats::load_admin_nav_counts(), server_status());
    render(&SystemPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::System, Some(&user), counts.ok()),
        tabs: TABS,
        status,
        script: static_assets::url(static_assets::ADMIN_SYSTEM_JS),
    })
}

pub(super) async fn status(Path(tab): Path<String>, _: Extension<SessionUser>) -> Response {
    match tab.as_str() {
        "server_status" => render(&server_status().await),
        "db_status" => render(&database_status().await),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Template)]
#[template(path = "admin/system/admin_system.html")]
struct SystemPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    tabs: [(&'static str, &'static str); 5],
    status: StatusView,
    script: String,
}
