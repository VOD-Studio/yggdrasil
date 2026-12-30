//! 账号资料页。密码和展示资料经原有的认证与写入接口更新。

use askama::Template;
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::Extension;

use crate::api::admin_stats;
use crate::components::admin_layout::AdminPage;
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Profile);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (counts, upload_settings) = tokio::join!(
        admin_stats::load_admin_nav_counts(),
        crate::api::settings::runtime_upload_settings(),
    );
    let counts = counts.ok();
    let initial = user
        .display_name
        .as_deref()
        .unwrap_or(&user.username)
        .chars()
        .next()
        .map_or_else(String::new, |initial| initial.to_uppercase().collect());
    render(&ProfilePage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Profile, Some(&user), counts),
        user: &user,
        admin_env_active: crate::api::auth::admin_env_active(),
        initial,
        max_file_size_mb: upload_settings.max_file_size_mb,
        script: static_assets::url(static_assets::ADMIN_PROFILE_JS),
    })
}

#[derive(Template)]
#[template(path = "admin/profile/admin_profile.html")]
struct ProfilePage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    user: &'a SessionUser,
    admin_env_active: bool,
    initial: String,
    max_file_size_mb: u32,
    script: String,
}
