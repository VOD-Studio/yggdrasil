//! 公共页面共用的页头、页脚、搜索面板和分享元信息。

use std::sync::LazyLock;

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
    pub(super) palette_css: String,
    pub(super) theme_style: &'static str,
    pub(super) speculation_rules: &'static str,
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
            palette_css: static_assets::url(static_assets::PALETTE_CSS),
            theme_style: crate::theme::THEME_SEGMENT_STYLE,
            speculation_rules: public_speculation_rules(),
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

/// 与 `ssr_cache` 公开页白名单对齐的 Speculation Rules JSON：
/// - 悬停（`moderate`）时仅预取可缓存的无查询串公开 HTML，几乎不打源站；
/// - 按下（`conservative`）时预渲染目标文档，配合跨文档视图转场做到近零等待；
/// - 排除 `/admin`、`/notes`、`/api`、外链与带查询串的地址，避免副作用与隐私泄漏。
fn public_speculation_rules() -> &'static str {
    static RULES: LazyLock<String> = LazyLock::new(|| {
        let mut patterns = Vec::with_capacity(
            crate::ssr_cache::CACHEABLE_PAGES.len() + crate::ssr_cache::CACHEABLE_PREFIXES.len(),
        );
        for page in crate::ssr_cache::CACHEABLE_PAGES {
            patterns.push(serde_json::json!({ "pathname": page, "search": "" }));
        }
        for prefix in crate::ssr_cache::CACHEABLE_PREFIXES {
            patterns.push(serde_json::json!({
                "pathname": format!("{prefix}:slug"),
                "search": "",
            }));
        }
        let condition = serde_json::json!({
            "and": [
                { "href_matches": patterns },
                {
                    "not": {
                        "selector_matches": "[rel~=\"external\"],[target=\"_blank\"],[download],[data-no-speculate]"
                    }
                }
            ]
        });
        serde_json::json!({
            "prefetch": [{ "where": condition, "eagerness": "moderate" }],
            "prerender": [{ "where": condition, "eagerness": "conservative" }],
        })
        .to_string()
    });
    RULES.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speculation_rules_cover_only_cacheable_public_routes() {
        let value: serde_json::Value =
            serde_json::from_str(public_speculation_rules()).expect("合法 JSON");
        let prefetch = &value["prefetch"][0];
        let prerender = &value["prerender"][0];
        assert_eq!(prefetch["eagerness"], "moderate");
        assert_eq!(prerender["eagerness"], "conservative");
        let matches = prefetch["where"]["and"][0]["href_matches"]
            .as_array()
            .expect("href_matches 为数组");
        let pathnames: Vec<&str> = matches
            .iter()
            .map(|item| {
                assert_eq!(item["search"], "");
                item["pathname"].as_str().expect("pathname 为字符串")
            })
            .collect();
        for page in crate::ssr_cache::CACHEABLE_PAGES {
            assert!(pathnames.contains(&page), "缺少固定公开页 {page}");
        }
        for prefix in crate::ssr_cache::CACHEABLE_PREFIXES {
            let expected = format!("{prefix}:slug");
            assert!(
                pathnames.contains(&expected.as_str()),
                "缺少公开页前缀 {expected}"
            );
        }
        assert!(pathnames
            .iter()
            .all(|path| !path.starts_with("/admin") && !path.starts_with("/notes")));
    }
}
