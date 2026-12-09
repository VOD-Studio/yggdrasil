//! 后台友链表单、顺序与列表片段。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::api::{admin_stats, friends};
use crate::components::admin_layout::AdminPage;
use crate::models::{friend_link::FriendLink, user::SessionUser};
use crate::static_assets;
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    headers: HeaderMap,
) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::FriendsAdmin);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (links, counts) = tokio::join!(
        FriendList::load(&headers),
        admin_stats::load_admin_nav_counts(),
    );
    render(&FriendsPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::FriendsAdmin, Some(&user), counts.ok()),
        links,
        script: static_assets::url(static_assets::ADMIN_FRIENDS_JS),
    })
}

pub(super) async fn fragment(user: Option<Extension<SessionUser>>, headers: HeaderMap) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    render(&FriendList::load(&headers).await)
}

#[derive(Template)]
#[template(path = "admin/friends/admin_friends.html")]
struct FriendsPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    links: FriendList,
    script: String,
}

#[derive(Template)]
#[template(path = "admin/friends/admin_friends_list.html")]
struct FriendList {
    rows: Option<Vec<FriendRow>>,
    next_order: i32,
}

impl FriendList {
    async fn load(headers: &HeaderMap) -> Self {
        let rows = friends::list_all_friend_links_request(Some(headers))
            .await
            .ok();
        let next_order = rows
            .as_ref()
            .and_then(|list| list.iter().map(|row| row.sort_order).max())
            .map_or(10, |order| order.saturating_add(10));
        Self {
            rows: rows.map(|rows| rows.into_iter().enumerate().map(FriendRow::new).collect()),
            next_order,
        }
    }
}

struct FriendRow {
    link: FriendLink,
    host: String,
    initial: String,
    control_label: String,
}

impl FriendRow {
    fn new((index, link): (usize, FriendLink)) -> Self {
        let host = link
            .url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        let initial = link
            .name
            .trim()
            .chars()
            .next()
            .map_or_else(|| "?".into(), |initial| initial.to_uppercase().collect());
        let control_label = format!("调整「{}」的顺序，当前第 {} 位", link.name, index + 1);
        Self {
            link,
            host,
            initial,
            control_label,
        }
    }
}
