//! 归档与标签详情共用的文档和文章列表片段。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};
use chrono::{DateTime, Datelike, Utc};
use serde::Deserialize;

use crate::api::{error::ApiError, posts, settings};
use crate::components::{mascot::Mascot, ui::IconName};
use crate::models::{archive::ArchivePost, post::PostListItem, post::Tag, share::ShareContext};
use crate::routes::{match_route, Route, RouteTarget};
use crate::ssr_cache::SsrBypassed;
use crate::{static_assets, utils::time};

use super::{public::PublicShell, render, spliced, Document};

const TAG_PREVIEW: usize = 16;
const ARCHIVE_FRAGMENT: &str = "/api/archives/list-html";
const TAG_FRAGMENT_PREFIX: &str = "/api/archive-tags";
const TAG_FRAGMENT_ROUTE: &str = "/api/archive-tags/{tag}";

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/archives", get(archives))
        .route("/tags/{tag}", get(tag))
        .route(ARCHIVE_FRAGMENT, get(archive_fragment))
        .route(TAG_FRAGMENT_ROUTE, get(tag_fragment))
}

async fn archives(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    page(&uri, share, bypass, Index::Archive).await
}

async fn tag(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    let Some(RouteTarget::Tag { tag }) = match_route(uri.path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    page(&uri, share, bypass, Index::Tag(&tag)).await
}

async fn page(
    uri: &axum::http::Uri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
    index: Index<'_>,
) -> Response {
    let path = uri.path();
    let route = uri.path_and_query().map_or(path, |value| value.as_str());
    let share = share.map(|Extension(share)| share).unwrap_or_default();
    let bypass = bypass.map(|Extension(value)| value);
    if let Some(response) = spliced::try_serve(path, route, &share, bypass) {
        return response;
    }
    let generation = crate::ssr_cache::current_generation(path);
    let (posts, tags, settings) = tokio::join!(
        index.posts(1),
        posts::list_public_tags(),
        settings::get_site_settings(),
    );
    let title = index.document_title();
    let github_url = settings
        .map(|settings| settings.github_url)
        .unwrap_or_default();
    let raw_tags = tags.map(|response| response.tags).unwrap_or_default();
    let fragment_url = path.strip_prefix("/tags/").map_or_else(
        || ARCHIVE_FRAGMENT.to_owned(),
        |segment| format!("{TAG_FRAGMENT_PREFIX}/{segment}"),
    );
    let build = |render_route: &str| {
        let doc = Document::new(&title, render_route);
        let shell = PublicShell::new(&doc, share.clone(), github_url.clone());
        let tags = tag_links(&raw_tags, index.tag());
        let listing = posts.as_ref().ok().map(Listing::from_posts);
        IndexPage {
            doc,
            shell,
            tag: index.tag(),
            expandable: tags.len() > TAG_PREVIEW,
            tags,
            listing,
            fragment_url: fragment_url.clone(),
            labels: IndexLabels::new(index),
            back: IconName::ArrowLeft,
            script: static_assets::url(static_assets::ARCHIVES_JS),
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
struct ArchivePageQuery {
    page: Option<i32>,
}

async fn archive_fragment(Query(query): Query<ArchivePageQuery>) -> Response {
    fragment(Index::Archive, query.page.unwrap_or(1)).await
}

async fn tag_fragment(OriginalUri(uri): OriginalUri) -> Response {
    let Some(path) = uri.path().strip_prefix(TAG_FRAGMENT_PREFIX) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = format!("/tags{path}");
    let Some(RouteTarget::Tag { tag }) = match_route(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    fragment(Index::Tag(&tag), 1).await
}

async fn fragment(index: Index<'_>, page: i32) -> Response {
    let response = match index.posts(page).await {
        Ok(posts) => render(&IndexFragment {
            first: page <= 1,
            listing: Listing::from_posts(&posts),
            labels: IndexLabels::new(index),
        }),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Clone, Copy)]
enum Index<'a> {
    Archive,
    Tag(&'a str),
}

impl<'a> Index<'a> {
    fn tag(self) -> Option<&'a str> {
        match self {
            Self::Archive => None,
            Self::Tag(tag) => Some(tag),
        }
    }

    fn document_title(self) -> std::borrow::Cow<'a, str> {
        match self {
            Self::Archive => "归档 · Yggdrasil".into(),
            Self::Tag(tag) => format!("{tag} · 标签 · Yggdrasil").into(),
        }
    }

    async fn posts(self, page: i32) -> Result<IndexPosts<'a>, ApiError> {
        match self {
            Self::Archive => Ok(IndexPosts::Archive(posts::list_archive_posts(page).await?)),
            Self::Tag(tag) => Ok(IndexPosts::Tag {
                response: posts::get_posts_by_tag(tag.to_owned()).await?,
                tag,
            }),
        }
    }
}

enum IndexPosts<'a> {
    Archive(posts::ArchiveResponse),
    Tag {
        response: crate::api::posts::PostListResponse,
        tag: &'a str,
    },
}

#[derive(Template)]
#[template(path = "pages/archives/archives.html")]
struct IndexPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    tag: Option<&'a str>,
    tags: Vec<TagLink<'a>>,
    expandable: bool,
    listing: Option<Listing<'a>>,
    fragment_url: String,
    labels: IndexLabels,
    back: IconName,
    script: String,
}

#[derive(Template)]
#[template(path = "pages/archives/archive_fragment.html")]
struct IndexFragment<'a> {
    first: bool,
    listing: Listing<'a>,
    labels: IndexLabels,
}

struct IndexLabels {
    empty_title: &'static str,
    empty_description: &'static str,
    mascot: Option<&'static str>,
    empty_icon: IconName,
    error_title: &'static str,
    retry: IconName,
    loader: IconName,
}

impl IndexLabels {
    fn new(index: Index<'_>) -> Self {
        let (empty_title, empty_description, mascot, error_title) = match index {
            Index::Archive => (
                "还没有文章",
                "发布文章后，这里会按年份排好。",
                None,
                "归档暂时没能加载",
            ),
            Index::Tag(_) => (
                "这个标签下还没有文章",
                "换一个标签，或者回到全部归档看看。",
                Some(Mascot::Doze.src()),
                "这个标签下的文章暂时没能加载",
            ),
        };
        Self {
            empty_title,
            empty_description,
            mascot,
            empty_icon: IconName::Inbox,
            error_title,
            retry: IconName::RotateCw,
            loader: IconName::LoaderCircle,
        }
    }
}

struct TagLink<'a> {
    name: &'a str,
    count: i64,
    current: bool,
    extra: bool,
    href: String,
}

fn tag_links<'a>(tags: &'a [Tag], current: Option<&str>) -> Vec<TagLink<'a>> {
    tags.iter()
        .enumerate()
        .map(|(index, tag)| {
            let current = current == Some(tag.name.as_str());
            TagLink {
                name: &tag.name,
                count: tag.post_count,
                current,
                extra: index >= TAG_PREVIEW && !current,
                href: if current {
                    Route::Archives.to_string()
                } else {
                    Route::TagDetail {
                        tag: tag.name.clone(),
                    }
                    .to_string()
                },
            }
        })
        .collect()
}

struct Listing<'a> {
    groups: Vec<YearGroup<'a>>,
    summary: String,
    total: i64,
    count: usize,
    has_more: bool,
    limit_note: Option<String>,
}

impl<'a> Listing<'a> {
    fn full_page(&self) -> bool {
        self.count >= posts::ARCHIVE_PAGE_SIZE
    }

    fn from_posts(posts: &'a IndexPosts<'a>) -> Self {
        match posts {
            IndexPosts::Archive(response) => {
                let rows = response
                    .posts
                    .iter()
                    .map(IndexRow::from)
                    .collect::<Vec<_>>();
                let count = rows.len();
                let total = response.total;
                let has_more = (count as i64) < total;
                let summary = archive_summary(&rows, total, has_more);
                Self {
                    groups: group_by_year(rows, None),
                    summary,
                    total,
                    count,
                    has_more,
                    limit_note: None,
                }
            }
            IndexPosts::Tag { response, tag } => {
                let rows: Vec<_> = response.posts.iter().map(IndexRow::from).collect();
                let count = rows.len();
                let total = response.total;
                let summary = rows
                    .iter()
                    .map(|row| row.date)
                    .max()
                    .map(|latest| {
                        format!("{total} 篇文章，最近一篇写于 {}。", time::ymd(&latest, '.'))
                    })
                    .unwrap_or_else(|| "还没有文章。".to_owned());
                let limit_note = (total > count as i64)
                    .then(|| format!("共 {total} 篇，这里列出最近的 {count} 篇。"));
                Self {
                    groups: group_by_year(rows, Some(tag)),
                    summary,
                    total,
                    count,
                    has_more: false,
                    limit_note,
                }
            }
        }
    }
}

struct IndexRow<'a> {
    id: i32,
    slug: &'a str,
    title: &'a str,
    date: DateTime<Utc>,
    tags: &'a [String],
}

impl<'a> From<&'a ArchivePost> for IndexRow<'a> {
    fn from(post: &'a ArchivePost) -> Self {
        Self {
            id: post.id,
            slug: &post.slug,
            title: &post.title,
            date: post.published_at,
            tags: &post.tags,
        }
    }
}

impl<'a> From<&'a PostListItem> for IndexRow<'a> {
    fn from(post: &'a PostListItem) -> Self {
        Self {
            id: post.id,
            slug: &post.slug,
            title: &post.title,
            date: post.published_at.unwrap_or(post.created_at),
            tags: &post.tags,
        }
    }
}

impl IndexRow<'_> {
    fn href(&self) -> String {
        Route::PostDetail {
            slug: self.slug.to_owned(),
        }
        .to_string()
    }

    fn datetime(&self) -> String {
        time::ymd(&self.date, '-')
    }

    fn day(&self) -> String {
        time::md(&self.date, '.')
    }

    fn visible_tags(&self, hide_tag: &Option<&str>) -> String {
        let mut tags = self
            .tags
            .iter()
            .map(String::as_str)
            .filter(|tag| Some(*tag) != *hide_tag);
        match (tags.next(), tags.next()) {
            (Some(first), Some(second)) => format!("{first} · {second}"),
            (Some(first), None) => first.to_owned(),
            _ => String::new(),
        }
    }
}

struct YearGroup<'a> {
    year: i32,
    rows: Vec<IndexRow<'a>>,
    hide_tag: Option<&'a str>,
}

fn group_by_year<'a>(rows: Vec<IndexRow<'a>>, hide_tag: Option<&'a str>) -> Vec<YearGroup<'a>> {
    let mut groups: Vec<YearGroup<'_>> = Vec::new();
    for row in rows {
        let year = row.date.year();
        match groups.last_mut() {
            Some(group) if group.year == year => group.rows.push(row),
            _ => groups.push(YearGroup {
                year,
                rows: vec![row],
                hide_tag,
            }),
        }
    }
    groups
}

fn archive_summary(rows: &[IndexRow<'_>], total: i64, has_more: bool) -> String {
    match (rows.first(), rows.last()) {
        (Some(newest), Some(oldest)) if !has_more => {
            let (from, to) = (oldest.date.year(), newest.date.year());
            if from == to {
                format!("{total} 篇文章，写于 {to}。")
            } else {
                format!("{total} 篇文章，写于 {from} — {to}。")
            }
        }
        (Some(newest), _) => format!(
            "{total} 篇文章，最近一篇写于 {}。",
            time::ymd(&newest.date, '.')
        ),
        _ => "还没有文章。".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::post::PostStatus;
    use chrono::TimeZone;

    fn row(id: i32, y: i32, m: u32, d: u32) -> IndexRow<'static> {
        IndexRow {
            id,
            slug: "",
            title: "",
            date: Utc.with_ymd_and_hms(y, m, d, 8, 0, 0).unwrap(),
            tags: &[],
        }
    }

    #[test]
    fn groups_adjacent_rows_by_year() {
        let rows = vec![
            row(1, 2026, 10, 15),
            row(2, 2026, 1, 2),
            row(3, 2024, 5, 22),
        ];
        let groups = group_by_year(rows, None);
        let years: Vec<_> = groups.iter().map(|g| (g.year, g.rows.len())).collect();
        assert_eq!(years, [(2026, 2), (2024, 1)]);
        assert!(group_by_year(Vec::new(), None).is_empty());
    }

    #[test]
    fn summary_names_the_year_range_only_when_everything_is_loaded() {
        let rows = [row(1, 2026, 10, 15), row(2, 2020, 12, 11)];
        assert_eq!(
            archive_summary(&rows, 2, false),
            "2 篇文章，写于 2020 — 2026。"
        );
        assert_eq!(
            archive_summary(&rows, 150, true),
            "150 篇文章，最近一篇写于 2026.10.15。"
        );
        assert_eq!(
            archive_summary(&rows[..1], 1, false),
            "1 篇文章，写于 2026。"
        );
        assert_eq!(archive_summary(&[], 0, false), "还没有文章。");
    }

    #[test]
    fn collapsed_tags_still_show_the_current_one() {
        let tags: Vec<Tag> = (0..20)
            .map(|i| Tag {
                id: i,
                name: format!("t{i}"),
                post_count: 100 - i64::from(i),
            })
            .collect();
        assert_eq!(
            tag_links(&tags, None)
                .iter()
                .filter(|tag| !tag.extra)
                .count(),
            TAG_PREVIEW
        );
        let selected = tag_links(&tags, Some("t19"));
        assert_eq!(
            selected.iter().filter(|tag| !tag.extra).count(),
            TAG_PREVIEW + 1
        );
        assert!(selected[19].current);
        assert_eq!(selected[19].href, "/archives");
        assert_eq!(
            tag_links(&tags, Some("t3"))
                .iter()
                .filter(|tag| !tag.extra)
                .count(),
            TAG_PREVIEW
        );
    }

    #[test]
    fn tag_summary_uses_the_latest_publication_or_creation_date() {
        let mut post = PostListItem {
            id: 1,
            author_id: 1,
            title: "标签文章".into(),
            slug: "tagged".into(),
            summary: None,
            status: PostStatus::Published,
            created_at: Utc.with_ymd_and_hms(2026, 7, 20, 0, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2026, 7, 20, 0, 0, 0).unwrap(),
            published_at: None,
            deleted_at: None,
            tags: vec!["当前".into(), "一".into(), "二".into(), "三".into()],
            cover_image: None,
            reading_time: 1,
            word_count: 0,
        };
        let without_publication = post.clone();
        post.id = 2;
        post.published_at = Some(Utc.with_ymd_and_hms(2026, 7, 10, 0, 0, 0).unwrap());
        let posts = IndexPosts::Tag {
            response: posts::PostListResponse {
                posts: vec![post, without_publication],
                total: 3,
            },
            tag: "当前",
        };
        let listing = Listing::from_posts(&posts);
        assert_eq!(listing.summary, "3 篇文章，最近一篇写于 2026.07.20。");
        assert_eq!(
            listing.limit_note.as_deref(),
            Some("共 3 篇，这里列出最近的 2 篇。")
        );
        let row = &listing.groups[0].rows[1];
        assert_eq!(row.href(), "/post/tagged");
        assert_eq!(row.datetime(), "2026-07-20");
        assert_eq!(row.visible_tags(&Some("当前")), "一 · 二");
    }
}
