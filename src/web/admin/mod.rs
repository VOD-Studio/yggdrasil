//! 后台页面共用的服务端外壳、导航与会话。

mod assets;
mod comments;
mod dashboard;
mod friends;
mod logs;
mod mcp;
mod note_edit;
mod notebooks;
mod notes;
mod posts;
mod preview;
mod profile;
mod runner;
mod settings;
mod system;
mod write;

use askama::Template;
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::{routing::get, Router};

use crate::api::admin_stats::AdminNavCounts;
use crate::components::admin_layout::{
    admin_crumbs, nav_count, AdminPage, AdminSection, NAV_GROUPS, SIDEBAR_PRELOAD_SCRIPT,
};
use crate::components::ui::{Crumb, IconName};
use crate::models::user::SessionUser;
use crate::static_assets;

use super::{render, Document};

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/admin", get(dashboard::page))
        .route("/admin/fragments/dashboard", get(dashboard::fragment))
        .route("/admin/comments", get(comments::page))
        .route("/admin/comments/{page}", get(comments::page))
        .route("/admin/fragments/comments", get(comments::fragment))
        .route("/admin/friends", get(friends::page))
        .route("/admin/fragments/friends", get(friends::fragment))
        .route("/admin/logs", get(logs::page))
        .route("/admin/fragments/logs", get(logs::fragment))
        .route("/admin/mcp", get(mcp::page))
        .route("/admin/notes", get(notes::page))
        .route("/admin/notebooks", get(notebooks::page))
        .route("/admin/assets", get(assets::page))
        .route("/admin/fragments/assets", get(assets::grid))
        .route("/admin/fragments/assets/{id}", get(assets::detail))
        .route("/admin/fragments/notebooks", get(notebooks::grid))
        .route("/admin/fragments/notebooks/{id}", get(notebooks::editor))
        .route("/admin/fragments/notes", get(notes::fragment))
        .route("/admin/notes/new", get(note_edit::new_page))
        .route("/admin/notes/edit/{id}", get(note_edit::edit_page))
        .route("/admin/fragments/notes/edit/{id}", get(note_edit::fragment))
        .route(
            "/admin/fragments/notes/edit/{id}/preview",
            get(note_edit::preview),
        )
        .route("/admin/fragments/mcp", get(mcp::fragment))
        .route(
            "/admin/fragments/mcp-token/{id}",
            axum::routing::post(mcp::configs),
        )
        .route("/admin/posts", get(posts::page))
        .route("/admin/posts/trash", get(posts::page))
        .route("/admin/preview/{slug}", get(preview::page))
        .route("/admin/fragments/preview/{slug}", get(preview::fragment))
        .route("/admin/write", get(write::new_page))
        .route("/admin/write/{id}", get(write::edit_page))
        .route("/admin/fragments/write/{id}", get(write::fragment))
        .route("/admin/fragments/posts", get(posts::fragment))
        .route("/admin/fragments/posts/trash", get(posts::fragment))
        .route("/admin/runner", get(runner::page))
        .route("/admin/settings", get(settings::page))
        .route("/admin/system", get(system::page))
        .route("/admin/fragments/system/{tab}", get(system::status))
        .route(
            "/admin/fragments/system/query",
            axum::routing::post(system::sql::execute),
        )
        .route("/admin/profile", get(profile::page))
}

struct NavItem {
    label: &'static str,
    href: String,
    icon: IconName,
    active: bool,
    count: Option<(String, bool)>,
}

struct NavGroup {
    label: Option<&'static str>,
    items: Vec<NavItem>,
}

struct Avatar<'a> {
    name: &'a str,
    url: &'a str,
    initial: String,
}

impl<'a> Avatar<'a> {
    fn new(name: &'a str, url: &'a str) -> Self {
        Self {
            name,
            url: url.trim(),
            initial: name
                .chars()
                .next()
                .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect()),
        }
    }
}

struct AdminShell<'a> {
    user: Option<Avatar<'a>>,
    nav: Vec<NavGroup>,
    crumbs: Vec<Crumb>,
    title: &'static str,
    write: bool,
    fixed: bool,
    internal_scroll: bool,
    profile: bool,
    sidebar_preload: &'static str,
    theme_style: &'static str,
    theme_modes: [(IconName, &'static str, &'static str); 3],
    admin_css: String,
    admin_js: String,
    palette_js: String,
    asset_versions: String,
}

impl<'a> AdminShell<'a> {
    fn new(page: AdminPage, user: Option<&'a SessionUser>, counts: Option<AdminNavCounts>) -> Self {
        let active = AdminSection::of(page);
        let (crumbs, title) = admin_crumbs(page);
        let nav = NAV_GROUPS
            .into_iter()
            .map(|(label, sections)| NavGroup {
                label,
                items: sections
                    .iter()
                    .map(|&section| {
                        let (label, icon, route) = section.nav_item();
                        NavItem {
                            label,
                            href: route.to_string(),
                            icon,
                            active: active == Some(section),
                            count: nav_count(section, counts),
                        }
                    })
                    .collect(),
            })
            .collect();
        let internal_scroll = page.scrolls_internally();
        Self {
            user: user.map(|user| {
                Avatar::new(
                    user.display_name.as_deref().unwrap_or(&user.username),
                    user.avatar_url.as_deref().unwrap_or_default(),
                )
            }),
            nav,
            crumbs,
            title,
            write: page.is_write(),
            internal_scroll,
            fixed: internal_scroll || user.is_none(),
            profile: page == AdminPage::Profile,
            sidebar_preload: SIDEBAR_PRELOAD_SCRIPT,
            theme_style: crate::theme::THEME_SEGMENT_STYLE,
            theme_modes: [
                (IconName::Sun, "light", "浅色"),
                (IconName::Moon, "dark", "深色"),
                (IconName::Monitor, "system", "跟随系统"),
            ],
            admin_css: static_assets::url(static_assets::ADMIN_CSS),
            admin_js: static_assets::url(static_assets::ADMIN_SHELL_JS),
            palette_js: static_assets::url(static_assets::ADMIN_PALETTE_JS),
            asset_versions: static_assets::versions_json(),
        }
    }
}

#[derive(Template)]
#[template(path = "admin/shared/admin_auth_error.html")]
struct AuthErrorPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
}

fn auth_error(uri: OriginalUri, page: AdminPage) -> Response {
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    render(&AuthErrorPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(page, None, None),
    })
}
