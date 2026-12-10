//! 全文搜索文档与结果片段。初始查询随页面返回，后续由输入框局部更新。

use std::cmp::Reverse;

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Router};

use crate::api::{markdown, posts, settings};
use crate::components::palette::{contains_ci, highlight, snippet};
use crate::models::post::Tag;
use crate::models::share::ShareContext;
use crate::routes::Route;
use crate::{static_assets, utils::time};

use super::{public::PublicShell, render, Document};

const FRAGMENT_URL: &str = "/api/search/results-html";
const RESULT_LIMIT: usize = 50;
const SUGGESTED_TAGS: usize = 8;
const SNIPPET_RADIUS: usize = 40;
const RESULT_TAGS: usize = 4;

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/search", get(page))
        .route(FRAGMENT_URL, get(fragment))
}

fn query(params: Vec<(String, String)>) -> String {
    params
        .into_iter()
        .rev()
        .find_map(|(key, value)| (key == "q").then_some(value))
        .map(|value| value.trim().to_owned())
        .unwrap_or_default()
}

async fn page(
    OriginalUri(uri): OriginalUri,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let route = uri
        .path_and_query()
        .map_or(uri.path(), |value| value.as_str());
    let doc = Document::new("搜索 · Yggdrasil", route);
    let (body, settings) = tokio::join!(
        SearchBody::load(query(params), &headers),
        settings::get_site_settings()
    );
    let shell = PublicShell::new(
        &doc,
        share.map(|Extension(share)| share).unwrap_or_default(),
        settings.unwrap_or_default().github_url,
    );
    render(&SearchPage {
        doc,
        shell,
        body,
        fragment_url: FRAGMENT_URL,
        script: static_assets::url(static_assets::SEARCH_PAGE_JS),
    })
}

async fn fragment(Query(params): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    let body = SearchBody::load(query(params), &headers).await;
    (
        [(header::CACHE_CONTROL, "no-store")],
        render(&SearchFragment { body }),
    )
        .into_response()
}

#[derive(Template)]
#[template(path = "pages/search/search_page.html")]
struct SearchPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    body: SearchBody,
    fragment_url: &'static str,
    script: String,
}

#[derive(Template)]
#[template(path = "pages/search/search_fragment.html")]
struct SearchFragment {
    body: SearchBody,
}

struct SearchBody {
    query: String,
    status: String,
    content: Content,
}

enum Content {
    Suggestions(Vec<Tag>),
    Empty,
    Results(Vec<ResultRow>),
    Failed,
}

impl SearchBody {
    async fn load(query: String, headers: &HeaderMap) -> Self {
        let (status, content) = if query.is_empty() {
            let tags = posts::list_public_tags()
                .await
                .map(|tags| tags.tags.into_iter().take(SUGGESTED_TAGS).collect())
                .unwrap_or_default();
            (String::new(), Content::Suggestions(tags))
        } else {
            match posts::search_posts_request(Some(headers), query.clone()).await {
                Ok(hits) => {
                    let count = hits.len();
                    let status = if count >= RESULT_LIMIT {
                        format!(
                            "「{query}」找到 {RESULT_LIMIT} 篇以上，列出最相关的 {RESULT_LIMIT} 篇"
                        )
                    } else {
                        format!("「{query}」找到 {count} 篇")
                    };
                    let content = if count == 0 {
                        Content::Empty
                    } else {
                        Content::Results(result_rows(hits, &query))
                    };
                    (status, content)
                }
                Err(_) => ("搜索暂时未能完成，请重试".into(), Content::Failed),
            }
        };
        Self {
            query,
            status,
            content,
        }
    }
}

struct ResultRow {
    id: i32,
    href: String,
    title: Vec<(String, bool)>,
    excerpt: Option<Vec<(String, bool)>>,
    date: String,
    reading_time: u32,
    tags: Vec<(String, bool)>,
    latest_rank: usize,
}

fn result_rows(hits: Vec<posts::PostSearchHit>, query: &str) -> Vec<ResultRow> {
    let mut latest: Vec<_> = (0..hits.len()).collect();
    latest.sort_unstable_by_key(|&index| {
        let post = &hits[index].post;
        Reverse((post.published_at.unwrap_or(post.created_at), post.id))
    });
    let mut ranks = vec![0; latest.len()];
    for (rank, index) in latest.into_iter().enumerate() {
        ranks[index] = rank;
    }

    hits.into_iter()
        .zip(ranks)
        .map(
            |(posts::PostSearchHit { post, body_excerpt }, latest_rank)| ResultRow {
                id: post.id,
                href: Route::PostDetail { slug: post.slug }.to_string(),
                title: highlight(&post.title, query),
                excerpt: result_excerpt(post.summary.as_deref(), body_excerpt.as_deref(), query),
                date: time::ymd(&post.published_at.unwrap_or(post.created_at), '.'),
                reading_time: post.reading_time.max(1),
                tags: post
                    .tags
                    .into_iter()
                    .take(RESULT_TAGS)
                    .map(|tag| {
                        let matched = contains_ci(&tag, query);
                        (tag, matched)
                    })
                    .collect(),
                latest_rank,
            },
        )
        .collect()
}

fn result_excerpt(
    summary: Option<&str>,
    body: Option<&str>,
    query: &str,
) -> Option<Vec<(String, bool)>> {
    let marked = |text: &str| highlight(&snippet(text, query, SNIPPET_RADIUS), query);
    if let Some(body) = body {
        let plain = marked(&markdown::excerpt_text(body));
        // 若命中在链接地址等 Markdown 源码里，仍用转义后的原片段解释命中。
        return Some(if plain.iter().any(|(_, matched)| *matched) {
            plain
        } else {
            marked(body)
        });
    }

    summary.filter(|text| !text.trim().is_empty()).map(marked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn hit(id: i32, day: Option<u32>, created_day: u32) -> posts::PostSearchHit {
        let at = |d| Utc.with_ymd_and_hms(2026, 7, d, 0, 0, 0).unwrap();
        posts::PostSearchHit {
            post: crate::models::post::PostListItem {
                id,
                author_id: 1,
                title: format!("文章 {id}"),
                slug: format!("post-{id}"),
                summary: None,
                status: crate::models::post::PostStatus::Published,
                published_at: day.map(at),
                created_at: at(created_day),
                updated_at: at(created_day),
                deleted_at: None,
                tags: Vec::new(),
                cover_image: None,
                reading_time: 1,
                word_count: 0,
            },
            body_excerpt: None,
        }
    }

    #[test]
    fn result_rows_keep_relevance_and_rank_by_publication() {
        let posts = vec![
            hit(1, Some(2), 1),
            hit(2, None, 9),
            hit(3, Some(5), 1),
            hit(4, Some(5), 1),
        ];
        let rows = result_rows(posts, "文章");
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert_eq!(
            rows.iter().map(|row| row.latest_rank).collect::<Vec<_>>(),
            [3, 0, 2, 1]
        );
    }

    #[test]
    fn result_item_keeps_view_transition_markers_and_highlights_hits() {
        let mut item = hit(7, Some(3), 1);
        item.post.tags = vec!["Rust".to_string(), "其他".to_string()];
        item.post.summary = Some("提到 rust 语言与 <img>".to_string());
        let html = SearchFragment {
            body: SearchBody {
                query: "rust".into(),
                status: String::new(),
                content: Content::Results(result_rows(vec![item], "rust")),
            },
        }
        .render()
        .unwrap();
        assert!(html.contains(r#"id="search-result-0""#));
        assert!(html.contains(r#"data-vt-post-link="7""#));
        assert!(html.contains(r#"data-vt-post-id="7""#));
        assert!(html.contains(r#"data-vt-role="title""#));
        assert!(html.contains(r#"href="/post/post-7""#));
        assert!(html.contains("search-result-tag is-hit"));
        assert!(html.contains("<mark>rust</mark>"));
        assert!(!html.contains("<img>"));
    }

    #[test]
    fn body_excerpt_preserves_code_and_falls_back_to_markdown_source() {
        let mut item = hit(7, None, 1);
        item.post.summary = Some("原有摘要".into());
        item.body_excerpt =
            Some("一行 **说明**\n\n```ts\nconst scene = new THREE.Scene();\n```".into());
        let html = SearchFragment {
            body: SearchBody {
                query: "CONST".into(),
                status: String::new(),
                content: Content::Results(result_rows(vec![item], "CONST")),
            },
        }
        .render()
        .unwrap();
        assert!(html.contains("<mark>const</mark><span> scene = new THREE.Scene();</span>"));
        assert!(
            !html.contains("```ts") && !html.contains("**说明**") && !html.contains("原有摘要")
        );

        let excerpt =
            result_excerpt(None, Some("[文档](https://example.org/路径)"), "路径").unwrap();
        assert!(excerpt.contains(&("路径".into(), true)));
    }
}
