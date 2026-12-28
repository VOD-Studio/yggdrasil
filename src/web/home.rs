//! 首页及分页。文章区的失败重试复用完整文档中的列表和最新文章模板。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};
use chrono::{DateTime, Datelike, Utc};
use serde::Deserialize;

use crate::api::{
    posts::{self, PostListResponse, PostOutline},
    settings,
};
use crate::components::{mascot::Mascot, post::post_meta::group_digits, ui::IconName};
use crate::models::{
    note::RecentNote,
    post::{PostListItem, Tag},
    settings::HomeTagline,
    share::ShareContext,
};
use crate::routes::{match_route, Route, RouteTarget};
use crate::ssr_cache::SsrBypassed;
use crate::{static_assets, utils::time};

use super::{not_found, public::PublicShell, render, spliced, Document};

const POSTS_PER_PAGE: i32 = 10;
const RETRY_URL: &str = "/api/home/list-html";

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/", get(page))
        .route("/page/{page}", get(page))
        .route(RETRY_URL, get(fragment))
}

async fn page(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    let path = uri.path();
    let route = uri.path_and_query().map_or(path, |value| value.as_str());
    let share = share.map(|Extension(value)| value).unwrap_or_default();
    let bypass = bypass.map(|Extension(value)| value);
    let current = match match_route(path) {
        Some(RouteTarget::Home { page: None }) => 1,
        Some(RouteTarget::Home { page: Some(raw) }) => match raw.parse::<i32>() {
            Ok(page) => page.max(1),
            Err(_) => return not_found::page(route, Some(share)).await,
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if let Some(response) = spliced::try_serve(path, route, &share, bypass) {
        return response;
    }
    let generation = crate::ssr_cache::current_generation(path);
    let first = current == 1;
    let (posts, settings, desk) = tokio::join!(
        posts::list_published_posts(current, POSTS_PER_PAGE),
        settings::get_site_settings(),
        async {
            if first {
                let (tags, outline, notes) = tokio::join!(
                    posts::list_public_tags(),
                    posts::latest_post_outline(),
                    crate::cache::recent_public_notes(),
                );
                Some(DeskData {
                    tags: tags.map(|response| response.tags).unwrap_or_default(),
                    outline: outline.ok().flatten(),
                    notes: notes.unwrap_or_default(),
                })
            } else {
                None
            }
        },
    );
    let settings = settings.unwrap_or_default();
    let title = if first {
        std::borrow::Cow::Borrowed("Yggdrasil Blog")
    } else {
        format!("第 {current} 页 · Yggdrasil").into()
    };
    let build = |render_route: &str| {
        let doc = Document::new(&title, render_route);
        let desk = desk.as_ref().map(|data| Desk {
            tagline: settings.home_tagline(),
            tags: &data.tags,
            notes: &data.notes,
            outline: data.outline.as_ref(),
            wave: Mascot::Wave.src(),
        });
        let shell = PublicShell::new(&doc, share.clone(), settings.github_url.clone());
        let outline = desk.as_ref().and_then(|desk| desk.outline);
        HomePage {
            doc,
            shell,
            desk,
            listing: posts
                .as_ref()
                .ok()
                .map(|posts| Listing::new(current, posts, outline)),
            retry_outline: outline.map(|outline| outline.slug.as_str()),
            current,
            ui: HomeUi::new(),
            script: static_assets::url(static_assets::HOME_JS),
            retry_url: RETRY_URL,
        }
        .render()
    };
    if posts.is_ok() {
        spliced::render_and_store(path, route, share.clone(), generation, bypass, build)
    } else {
        spliced::render_and_store(path, route, share.clone(), generation, None, build)
    }
}

#[derive(Deserialize)]
struct RetryQuery {
    page: i32,
    outline: Option<String>,
}

async fn fragment(Query(query): Query<RetryQuery>) -> Response {
    let current = query.page.max(1);
    let (posts, outline) = tokio::join!(
        posts::list_published_posts(current, POSTS_PER_PAGE),
        async {
            if current != 1 || query.outline.is_none() {
                return None;
            }
            posts::latest_post_outline()
                .await
                .ok()
                .flatten()
                .filter(|outline| query.outline.as_deref() == Some(outline.slug.as_str()))
        },
    );
    let response = match posts {
        Ok(posts) => render(&HomeFragment {
            listing: Listing::new(current, &posts, outline.as_ref()),
            current,
            ui: HomeUi::new(),
        }),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

struct DeskData {
    tags: Vec<Tag>,
    outline: Option<PostOutline>,
    notes: Vec<RecentNote>,
}

struct Desk<'a> {
    tagline: HomeTagline,
    tags: &'a [Tag],
    notes: &'a [RecentNote],
    outline: Option<&'a PostOutline>,
    wave: &'static str,
}

impl Desk<'_> {
    fn top_tags(&self) -> &[Tag] {
        &self.tags[..self.tags.len().min(6)]
    }

    fn cloud(&self) -> &[Tag] {
        &self.tags[..self.tags.len().min(10)]
    }

    fn tag_href(&self, name: &str) -> String {
        Route::TagDetail { tag: name.into() }.to_string()
    }

    fn note_href(&self, slug: &str) -> String {
        Route::NoteDetail {
            slug: slug.into(),
            book: String::new(),
        }
        .to_string()
    }
}

#[derive(Template)]
#[template(path = "pages/home/home.html")]
struct HomePage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    desk: Option<Desk<'a>>,
    listing: Option<Listing<'a>>,
    retry_outline: Option<&'a str>,
    current: i32,
    ui: HomeUi,
    script: String,
    retry_url: &'static str,
}

#[derive(Template)]
#[template(path = "pages/home/home_fragment.html")]
struct HomeFragment<'a> {
    listing: Listing<'a>,
    current: i32,
    ui: HomeUi,
}

struct HomeUi {
    back: IconName,
    arrow: IconName,
    external: IconName,
    search: IconName,
    inbox: IconName,
    previous: IconName,
    next: IconName,
    sleepy: &'static str,
}

impl HomeUi {
    fn new() -> Self {
        Self {
            back: IconName::ArrowLeft,
            arrow: IconName::ArrowRight,
            external: IconName::ArrowUpRight,
            search: IconName::Search,
            inbox: IconName::Inbox,
            previous: IconName::ChevronLeft,
            next: IconName::ChevronRight,
            sleepy: Mascot::Sleepy.src(),
        }
    }
}

struct Listing<'a> {
    total: i64,
    page_count: u64,
    latest: Option<Latest<'a>>,
    months: Vec<MonthGroup<'a>>,
    empty_page: bool,
    previous_url: Option<String>,
    next_url: Option<String>,
}

impl<'a> Listing<'a> {
    fn new(current: i32, posts: &'a PostListResponse, outline: Option<&'a PostOutline>) -> Self {
        let total = posts.total;
        let page_count = (total.max(0) as u64).div_ceil(POSTS_PER_PAGE as u64).max(1);
        let first = current == 1;
        let latest = if first {
            posts.posts.first().map(|post| Latest {
                row: Row(post),
                outline: outline.filter(|outline| outline.slug == post.slug),
            })
        } else {
            None
        };
        let list = posts.posts.as_slice();
        let rows = if latest.is_some() { &list[1..] } else { list };
        let first_row = (i64::from(current) - 1) * i64::from(POSTS_PER_PAGE);
        let empty_page = rows.is_empty() && first_row >= total;
        let previous_url = if current > 2 {
            Some(Route::HomePage { page: current - 1 }.to_string())
        } else if current == 2 {
            Some(Route::Home.to_string())
        } else {
            None
        };
        let next_url = ((current as u64) < page_count).then(|| {
            Route::HomePage {
                page: current.saturating_add(1),
            }
            .to_string()
        });
        Self {
            total,
            page_count,
            latest,
            months: group_by_month(rows),
            empty_page,
            previous_url,
            next_url,
        }
    }
}

struct Latest<'a> {
    row: Row<'a>,
    outline: Option<&'a PostOutline>,
}

impl Latest<'_> {
    fn words(&self) -> String {
        group_digits(self.row.0.word_count)
    }

    fn tags(&self) -> String {
        self.row.0.tags.join(" · ")
    }

    fn remaining(&self, outline: &PostOutline) -> usize {
        (outline.total as usize).saturating_sub(outline.headings.len())
    }
}

struct Row<'a>(&'a PostListItem);

impl Row<'_> {
    fn href(&self) -> String {
        Route::PostDetail {
            slug: self.0.slug.clone(),
        }
        .to_string()
    }

    fn date(&self) -> String {
        time::md(&post_time(self.0), '.')
    }

    fn full_date(&self) -> String {
        time::ymd(&post_time(self.0), '.')
    }

    fn summary(&self) -> Option<&str> {
        self.0
            .summary
            .as_deref()
            .filter(|text| !text.trim().is_empty())
    }
}

fn post_time(post: &PostListItem) -> DateTime<Utc> {
    post.published_at.unwrap_or(post.created_at)
}

struct MonthGroup<'a> {
    label: String,
    rows: Vec<Row<'a>>,
}

fn group_by_month(posts: &[PostListItem]) -> Vec<MonthGroup<'_>> {
    let mut result: Vec<MonthGroup<'_>> = Vec::new();
    for group in posts.chunk_by(|left, right| {
        let left = post_time(left);
        let right = post_time(right);
        left.year() == right.year() && left.month() == right.month()
    }) {
        let date = post_time(&group[0]);
        result.push(MonthGroup {
            label: format!("{} · {:02}", date.year(), date.month()),
            rows: group.iter().map(Row).collect(),
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn post(id: i32, y: i32, m: u32, d: u32) -> PostListItem {
        let at = Utc.with_ymd_and_hms(y, m, d, 8, 0, 0).unwrap();
        PostListItem {
            id,
            author_id: 1,
            title: format!("文章 {id}"),
            slug: format!("post-{id}"),
            summary: None,
            status: crate::models::post::PostStatus::Published,
            published_at: Some(at),
            created_at: at,
            updated_at: at,
            deleted_at: None,
            tags: Vec::new(),
            cover_image: None,
            reading_time: 3,
            word_count: 900,
        }
    }

    #[test]
    fn groups_adjacent_posts_by_month() {
        let posts = [
            post(1, 2026, 10, 15),
            post(2, 2026, 9, 16),
            post(3, 2026, 9, 10),
            post(4, 2025, 9, 1),
        ];
        let groups = group_by_month(&posts);
        let labels: Vec<_> = groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["2026 · 10", "2026 · 09", "2025 · 09"]);
        assert_eq!(groups[1].rows.len(), 2);
    }
}
