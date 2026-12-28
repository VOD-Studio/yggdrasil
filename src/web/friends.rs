//! 友链页面与失败后单独重试的列表片段。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::api::friends::list_friend_links;
use crate::api::settings::{self, SiteCard};
use crate::components::ui::IconName;
use crate::models::friend_link::FriendLink;
use crate::models::share::ShareContext;
use crate::ssr_cache::SsrBypassed;
use crate::static_assets;

use super::public::PublicShell;
use super::{render, spliced, Document};

const RETRY_PATH: &str = "/api/friends/list-html";

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> axum::Router<S> {
    use axum::routing::get;

    axum::Router::new()
        .route("/friends", get(page))
        .route(RETRY_PATH, get(listing))
}

async fn page(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    let path = uri.path();
    let route = uri.path_and_query().map_or(path, |value| value.as_str());
    let share = share.map(|Extension(share)| share).unwrap_or_default();
    let bypass = bypass.map(|Extension(value)| value);
    if let Some(response) = spliced::try_serve(path, route, &share, bypass) {
        return response;
    }
    let generation = crate::ssr_cache::current_generation(path);
    let (links, settings, security) = tokio::join!(
        list_friend_links(),
        settings::get_site_settings(),
        settings::runtime_security_settings(),
    );
    let card = settings
        .as_ref()
        .ok()
        .map(|site| SiteCard::from_settings(site, &security.app_base_url));
    let github_url = settings.map(|site| site.github_url).unwrap_or_default();
    let feed = card.as_ref().map(SiteCard::feed_url);
    let mut rows = Vec::with_capacity(4);
    if let Some(card) = &card {
        rows.push(("名称", card.name.as_str(), false));
        if !card.url.is_empty() {
            rows.push(("地址", card.url.as_str(), true));
        }
        rows.push(("简介", card.description.as_str(), false));
        if let Some(feed) = feed.as_deref().filter(|_| !card.url.is_empty()) {
            rows.push(("订阅", feed, true));
        }
    }
    let build = |render_route: &str| {
        let doc = Document::new("友链 · Yggdrasil", render_route);
        let shell = PublicShell::new(&doc, share.clone(), github_url.clone());
        FriendsPage {
            doc,
            shell,
            rows,
            listing: FriendsListing::new(links.as_deref().ok()),
            script: static_assets::url(static_assets::FRIENDS_JS),
        }
        .render()
    };
    if links.is_ok() {
        spliced::render_and_store(path, route, share.clone(), generation, bypass, build)
    } else {
        spliced::render_and_store(path, route, share.clone(), generation, None, build)
    }
}

async fn listing() -> Response {
    let response = match list_friend_links().await {
        Ok(links) => render(&FriendsListing::new(Some(&links))),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Template)]
#[template(path = "pages/friends/friends.html")]
struct FriendsPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    rows: Vec<(&'static str, &'a str, bool)>,
    listing: FriendsListing<'a>,
    script: String,
}

#[derive(Template)]
#[template(path = "pages/friends/friends_listing.html")]
struct FriendsListing<'a> {
    links: Option<&'a [FriendLink]>,
    retry_path: &'static str,
    go: IconName,
    empty: IconName,
    retry: IconName,
    loader: IconName,
}

impl<'a> FriendsListing<'a> {
    fn new(links: Option<&'a [FriendLink]>) -> Self {
        Self {
            links,
            retry_path: RETRY_PATH,
            go: IconName::ArrowUpRight,
            empty: IconName::Users,
            retry: IconName::RotateCw,
            loader: IconName::LoaderCircle,
        }
    }

    fn initial(&self, name: &str) -> String {
        name.chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into())
    }

    fn display_host<'b>(&self, url: &'b str) -> &'b str {
        url.trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_drops_scheme_and_trailing_slash() {
        let listing = FriendsListing::new(None);
        assert_eq!(listing.display_host("https://example.com/"), "example.com");
        assert_eq!(
            listing.display_host("http://blog.example.dev/notes"),
            "blog.example.dev/notes"
        );
    }
}
