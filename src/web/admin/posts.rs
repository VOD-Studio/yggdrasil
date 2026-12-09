//! 后台文章与回收站共用分页模板，保留独立同源接口处理写入。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::api::error::ApiError;
use crate::api::posts::{self, AdminPostQuery, PostListResponse};
use crate::api::{admin_stats, settings};
use crate::components::admin_layout::AdminPage;
use crate::db::pool::get_conn;
use crate::models::post::{PostListItem, PostStats, PostStatus};
use crate::models::settings::TrashSettings;
use crate::models::user::SessionUser;
use crate::routes::Route;
use crate::static_assets;
use crate::utils::time::{hm, to_local, ymd};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

const PAGE_SIZE: i32 = 20;
const DAY_MS: i64 = 86_400_000;

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let trash = uri.0.path() == "/admin/posts/trash";
    let current = if trash {
        AdminPage::PostsTrash
    } else {
        AdminPage::Posts
    };
    let Some(Extension(user)) = user else {
        return auth_error(uri, current);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (content, counts, tags) = tokio::join!(
        PostTable::load(QueryList::default(), trash),
        async {
            if trash {
                admin_stats::load_admin_nav_counts().await
            } else {
                admin_stats::load_admin_nav_counts_for(0).await
            }
        },
        async {
            if trash {
                Vec::new()
            } else {
                posts::list_tags()
                    .await
                    .map(|list| list.tags.into_iter().map(|tag| tag.name).collect())
                    .unwrap_or_default()
            }
        },
    );
    let options = std::iter::once(("", "全部标签"))
        .chain(tags.iter().map(|tag| (tag.as_str(), tag.as_str())))
        .collect();
    let counts = counts.ok().and_then(|mut counts| {
        if !trash {
            counts.posts = content.post_total?;
        }
        Some(counts)
    });
    render(&PostsPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(current, Some(&user), counts),
        table: content,
        tags: options,
        script: static_assets::url(static_assets::ADMIN_POSTS_JS),
    })
}

pub(super) async fn fragment(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    Query(query): Query<QueryList>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    render(&PostTable::load(query, uri.0.path().ends_with("/trash")).await)
}

#[derive(Default, Deserialize)]
pub(super) struct QueryList {
    page: Option<i32>,
    q: Option<String>,
    status: Option<String>,
    tag: Option<String>,
}

#[derive(Template)]
#[template(path = "admin/posts/admin_posts.html")]
struct PostsPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    table: PostTable,
    tags: Vec<(&'a str, &'a str)>,
    script: String,
}

#[derive(Template)]
#[template(path = "admin/posts/admin_posts_table.html")]
struct PostTable {
    trash: bool,
    title: &'static str,
    page: i32,
    pages: i32,
    total: i64,
    rows: Vec<PostRow>,
    summary: String,
    post_total: Option<i64>,
    retention: Option<i32>,
    settings_loaded: bool,
    cleanup_off: bool,
    filtered: bool,
    drafts: bool,
    failed: bool,
}

impl PostTable {
    async fn load(query: QueryList, trash: bool) -> Self {
        let mut page = query.page.unwrap_or(1).clamp(1, 10_000);
        let status = match query.status.as_deref() {
            Some("published") => Some(PostStatus::Published),
            Some("draft") => Some(PostStatus::Draft),
            _ => None,
        };
        let filter = AdminPostQuery {
            search: query.q,
            status,
            tag: query.tag,
        };
        let filtered = filter.search.as_ref().is_some_and(|q| !q.is_empty())
            || filter.tag.as_ref().is_some_and(|tag| !tag.is_empty());
        let drafts = filter.status == Some(PostStatus::Draft);
        let list = |next| {
            let filter = filter.clone();
            async move {
                if trash {
                    posts::load_deleted_posts(next, PAGE_SIZE).await
                } else {
                    posts::load_admin_posts(next, PAGE_SIZE, filter).await
                }
            }
        };
        let context = async {
            if trash {
                let s = if let Ok(client) = get_conn().await {
                    settings::load_trash_settings(&client).await.ok()
                } else {
                    None
                };
                (s, None)
            } else {
                (None, posts::load_post_stats().await.ok())
            }
        };
        let (mut result, (settings, stats)) = tokio::join!(list(page), context);
        if let Ok(ref items) = result {
            let max = page_count(items.total);
            if page > max {
                page = max;
                result = list(page).await;
            }
        }
        Self::from_result(result, page, trash, filtered, drafts, settings, stats)
    }

    fn from_result(
        result: Result<PostListResponse, ApiError>,
        page: i32,
        trash: bool,
        filtered: bool,
        drafts: bool,
        settings: Option<TrashSettings>,
        stats: Option<PostStats>,
    ) -> Self {
        let (rows, total, failed) = match result {
            Ok(response) => (response.posts, response.total, false),
            Err(_) => (Vec::new(), 0, true),
        };
        let retention = settings
            .as_ref()
            .filter(|s| s.auto_purge_enabled)
            .map(|s| s.retention_days);
        let now = Utc::now();
        Self {
            trash,
            title: if trash { "回收站" } else { "文章" },
            page,
            pages: page_count(total),
            total,
            rows: rows
                .into_iter()
                .map(|post| PostRow::new(post, retention, now))
                .collect(),
            post_total: stats.as_ref().map(|stats| stats.total),
            summary: stats.map_or_else(String::new, |s| {
                let mut parts = vec![format!("{} 篇已发布", s.published)];
                if s.drafts > 0 {
                    parts.push(format!("草稿 {}", s.drafts));
                }
                if s.trash > 0 {
                    parts.push(format!("回收站 {}", s.trash));
                }
                parts.join(" · ")
            }),
            retention,
            cleanup_off: settings.as_ref().is_some_and(|s| !s.auto_purge_enabled),
            settings_loaded: settings.is_some(),
            filtered,
            drafts,
            failed,
        }
    }

    fn range(&self) -> String {
        if self.pages == 1 {
            format!("共 {} 篇", self.total)
        } else {
            let last = (i64::from(self.page) * i64::from(PAGE_SIZE)).min(self.total);
            let first = i64::from(self.page - 1) * i64::from(PAGE_SIZE) + 1;
            format!("第 {first}–{last} 篇，共 {} 篇", self.total)
        }
    }
}

fn page_count(total: i64) -> i32 {
    ((total + i64::from(PAGE_SIZE) - 1) / i64::from(PAGE_SIZE)).clamp(1, 10_000) as i32
}

struct PostRow {
    item: PostListItem,
    selection_label: String,
    preview: String,
    edit: String,
    public: String,
    date: Option<(String, String)>,
    deleted: Option<(String, String)>,
    tags: String,
    more: usize,
    remaining: Option<(i64, String)>,
}

impl PostRow {
    fn new(item: PostListItem, retention: Option<i32>, now: DateTime<Utc>) -> Self {
        let local_date = |dt: DateTime<Utc>, include_time| {
            let local = to_local(dt);
            let date = ymd(&local, '-');
            (
                dt.to_rfc3339(),
                if include_time {
                    format!("{date} {}", hm(&local))
                } else {
                    date
                },
            )
        };
        let remaining = retention.zip(item.deleted_at).map(|(retention, at)| {
            let days = days_left(at.timestamp_millis(), retention, now.timestamp_millis());
            let width = (days as f64 / f64::from(retention.max(1)) * 100.0).min(100.0);
            (days, format!("{width:.0}"))
        });
        Self {
            selection_label: format!("选择《{}》", item.title),
            preview: Route::PostPreview {
                slug: item.slug.clone(),
            }
            .to_string(),
            edit: Route::WriteEdit { id: item.id }.to_string(),
            public: Route::PostDetail {
                slug: item.slug.clone(),
            }
            .to_string(),
            date: item.published_at.map(|dt| local_date(dt, true)),
            deleted: item.deleted_at.map(|dt| local_date(dt, false)),
            tags: item
                .tags
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · "),
            more: item.tags.len().saturating_sub(2),
            remaining,
            item,
        }
    }

    fn published(&self) -> bool {
        self.item.status == PostStatus::Published
    }
}

/// 按实际剩余时长向上取整。自动清理任务到点后可能还未运行。
fn days_left(deleted_at_ms: i64, retention_days: i32, now_ms: i64) -> i64 {
    let remaining = deleted_at_ms + i64::from(retention_days) * DAY_MS - now_ms;
    (remaining.max(0) + DAY_MS - 1) / DAY_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_left_rounds_up_and_stops_at_zero() {
        const NOW: i64 = 1_760_000_000_000;
        assert_eq!(days_left(NOW, 30, NOW), 30);
        assert_eq!(days_left(NOW - 3_600_000, 30, NOW), 30);
        assert_eq!(days_left(NOW - 25 * DAY_MS - 3_600_000, 30, NOW), 5);
        assert_eq!(days_left(NOW - 30 * DAY_MS, 30, NOW), 0);
        assert_eq!(days_left(NOW - 40 * DAY_MS, 30, NOW), 0);
    }
}
