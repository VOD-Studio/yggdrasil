//! 公共页面共用的页头、页脚、搜索面板和分享元信息。

use askama::Template;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::components::nav::build_nav_items;
use crate::components::ui::IconName;
use crate::models::share::ShareContext;
use crate::static_assets;

use super::{render, Document};

#[derive(Template)]
#[template(path = "pages/article/article_failed.html")]
struct ReadingFailed<'a> {
    doc: Document<'a>,
    shell: PublicShell,
}

pub(super) fn load_failed(route: &str, share: ShareContext, github: String) -> Response {
    let doc = Document::new("Yggdrasil Blog", route);
    let shell = PublicShell::new(&doc, share, github);
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        render(&ReadingFailed { doc, shell }),
    )
        .into_response()
}

pub(super) struct PublicShell {
    pub(super) nav: Vec<crate::components::nav::NavItemConfig>,
    pub(super) main_width: &'static str,
    pub(super) search_active: bool,
    pub(super) github_url: String,
    pub(super) script: String,
    pub(super) palette_script: String,
    pub(super) theme_style: &'static str,
    pub(super) share: ShareContext,
    pub(super) theme_modes: [(IconName, &'static str, &'static str); 3],
    pub(super) search_icon: IconName,
    pub(super) menu_icon: IconName,
    pub(super) github_icon: IconName,
    pub(super) up_icon: IconName,
}

impl PublicShell {
    pub(super) fn new(doc: &Document<'_>, share: ShareContext, github_url: String) -> Self {
        let path = doc
            .route
            .split_once('?')
            .map_or(doc.route, |(path, _)| path);
        let main_width = if crate::routes::is_post_path(path) {
            "site-width-article"
        } else if crate::routes::is_showcase_path(path) {
            "site-width-showcase"
        } else {
            "site-width-default"
        };
        Self {
            nav: build_nav_items(path),
            main_width,
            search_active: path == "/search",
            github_url,
            script: static_assets::url(static_assets::PUBLIC_JS),
            palette_script: static_assets::url(static_assets::PALETTE_JS),
            theme_style: crate::theme::THEME_SEGMENT_STYLE,
            share,
            theme_modes: [
                (IconName::Sun, "light", "浅色"),
                (IconName::Moon, "dark", "深色"),
                (IconName::Monitor, "system", "跟随系统"),
            ],
            search_icon: IconName::Search,
            menu_icon: IconName::Menu,
            github_icon: IconName::Github,
            up_icon: IconName::ArrowUp,
        }
    }
}
