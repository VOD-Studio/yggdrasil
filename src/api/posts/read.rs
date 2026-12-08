//! 文章详情与首页目录预览查询接口。
//!
//! 提供按 id（管理员）、按 slug（公开，含上下篇导航）、管理员预览（含草稿）以及
//! 首页最新一篇目录预览四种读接口。
//! Leptos server function，注册在 `/api` 路径下。

use crate::api::error::ApiError;
use leptos::prelude::*;
#[cfg(feature = "server")]
use std::sync::Arc;

#[cfg(feature = "server")]
use super::helpers::row_to_post_full;
#[cfg(feature = "server")]
use super::queries::{self, POST_TAGS_AGG, POST_TAGS_FROM};
#[cfg(feature = "server")]
use super::types::{PostOutline, OUTLINE_PREVIEW_LIMIT};
use super::types::{PublicPostResponse, SinglePostResponse};
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::models::{post::Post, public_post::PublicPost};

admin_endpoint! {
    GetPostById, "get_post_by_id", get_post_by_id_request(headers);
    /// 根据文章 id 获取详情（admin 权限，不缓存）。
    pub async fn get_post_by_id(post_id: i32) -> Result<SinglePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let post = queries::fetch_post_by_id(&client, post_id, None).await?;
        Ok(SinglePostResponse { post })
    }
}

/// 旧客户端的公开文章详情接口，返回包含 Markdown 的完整响应。
#[cfg_attr(not(feature = "server"), server(GetPostBySlug, endpoint = "get_post_by_slug", input = leptos::server_fn::codec::Json))]
pub async fn get_post_by_slug(slug: String) -> Result<SinglePostResponse, ApiError> {
    Ok(SinglePostResponse {
        post: read_published_post(&slug, true).await?,
    })
}

/// 阅读页使用独立协议，避免新部署破坏已打开页面的旧客户端。
#[cfg_attr(not(feature = "server"), server(GetPublicPostBySlug, endpoint = "get_public_post_by_slug", input = leptos::server_fn::codec::Json))]
pub async fn get_public_post_by_slug(slug: String) -> Result<PublicPostResponse, ApiError> {
    Ok(PublicPostResponse {
        post: load_public_post(&slug).await?.as_deref().cloned(),
    })
}

/// 阅读页直接使用缓存中的正文，不复制整篇文章。
#[cfg(feature = "server")]
pub(crate) async fn load_public_post(slug: &str) -> Result<Option<Arc<PublicPost>>, ApiError> {
    let (cache_gen, cached) = crate::cache::get_post_by_slug(slug).await;
    if let Some(post) = cached {
        return Ok(Some(post));
    }
    let post = read_published_post(slug, false)
        .await?
        .map(|post| Arc::new(PublicPost::from(post)));
    if let Some(post) = &post {
        crate::cache::set_post_by_slug(cache_gen, slug, Arc::clone(post)).await;
    }
    Ok(post)
}

#[cfg(feature = "server")]
async fn read_published_post(slug: &str, include_markdown: bool) -> Result<Option<Post>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;

    // 阅读页只在旧数据缺少渲染结果或阅读统计时读取 Markdown。
    let row = client
        .query_opt(
            &format!(
                "SELECT
                    p.id, p.author_id, p.title, p.slug, p.summary,
                    CASE WHEN $2 OR p.content_html IS NULL OR p.word_count <= 0 OR p.reading_time <= 0
                         THEN p.content_md END AS content_md,
                    p.content_html, p.toc_html,
                    p.status, p.published_at, p.created_at, p.updated_at, p.cover_image,
                    p.word_count, p.reading_time,
                    {POST_TAGS_AGG},
                    prev.title AS prev_title, prev.slug AS prev_slug,
                    next.title AS next_title, next.slug AS next_slug
                 {POST_TAGS_FROM}
                 LEFT JOIN LATERAL (
                     SELECT title, slug FROM posts
                     WHERE (COALESCE(published_at, created_at), id)
                           < (COALESCE(p.published_at, p.created_at), p.id)
                       AND status = 'published'
                       AND deleted_at IS NULL
                     ORDER BY COALESCE(published_at, created_at) DESC, id DESC
                     LIMIT 1
                 ) prev ON true
                 LEFT JOIN LATERAL (
                     SELECT title, slug FROM posts
                     WHERE (COALESCE(published_at, created_at), id)
                           > (COALESCE(p.published_at, p.created_at), p.id)
                       AND status = 'published'
                       AND deleted_at IS NULL
                     ORDER BY COALESCE(published_at, created_at) ASC, id ASC
                     LIMIT 1
                 ) next ON true
                 WHERE p.slug = $1 AND p.status = 'published' AND p.deleted_at IS NULL
                 GROUP BY p.id, prev.title, prev.slug, next.title, next.slug"
            ),
            &[&slug, &include_markdown],
        )
        .await
        .map_err(AppError::query)?;

    match row {
        Some(row) => Ok(Some(row_to_post_full(&row).await?)),
        None => Ok(None),
    }
}

admin_endpoint! {
    GetPostPreview, "get_post_preview", get_post_preview_request(headers);
    /// 管理员按 slug 预览文章（含草稿），不缓存、不带上下篇导航。
    pub async fn get_post_preview(slug: String) -> Result<SinglePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let post = queries::fetch_post_by_slug(&client, &slug, false).await?;
        Ok(SinglePostResponse { post })
    }
}

/// 获取最新一篇已发布文章的目录预览；没有文章或文章没有小节时返回 `None`。
///
/// 排序与 `list_published_posts` 一致，前台再用 slug 核对首篇，防止两次读取之间
/// 有新文章发布造成错配。
#[cfg(feature = "server")]
pub async fn latest_post_outline() -> Result<Option<PostOutline>, ApiError> {
    let (cache_gen, cached) = crate::cache::get_latest_outline().await;
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let row = client
        .query_opt(
            "SELECT slug, toc_html FROM posts
             WHERE status = 'published' AND deleted_at IS NULL
             ORDER BY COALESCE(published_at, created_at) DESC, id DESC
             LIMIT 1",
            &[],
        )
        .await
        .map_err(AppError::query)?;
    let outline = row.and_then(|row| {
        let toc: Option<String> = row.get("toc_html");
        outline_from_toc(row.get("slug"), toc.as_deref().unwrap_or_default())
    });
    crate::cache::set_latest_outline(cache_gen, outline.clone()).await;
    Ok(outline)
}

#[cfg(feature = "server")]
fn outline_from_toc(slug: String, toc_html: &str) -> Option<PostOutline> {
    let sections = crate::utils::toc::toc_sections(toc_html, OUTLINE_PREVIEW_LIMIT);
    (sections.total > 0).then(|| PostOutline {
        slug,
        total: u32::try_from(sections.total).unwrap_or(u32::MAX),
        headings: sections.headings,
    })
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn article_without_headings_has_no_outline() {
        assert_eq!(outline_from_toc("a".into(), ""), None);
    }

    #[test]
    fn outline_keeps_six_headings_and_total() {
        let md: String = (1..=8)
            .map(|i| format!("## 第 {i} 节\n\n正文\n\n"))
            .collect();
        let toc = crate::api::markdown::render_markdown_enhanced(&md).toc_html;
        let outline = outline_from_toc("post".into(), &toc).expect("有小节");
        assert_eq!(outline.slug, "post");
        assert_eq!(outline.total, 8);
        assert_eq!(outline.headings.len(), OUTLINE_PREVIEW_LIMIT);
        assert_eq!(outline.headings[0], "第 1 节");
    }

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn adjacent_links_traverse_tied_and_null_published_timestamps() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, _client) = crate::db::fresh_db(
                "ygg_mcp_test",
                "TRUNCATE users RESTART IDENTITY CASCADE;
                 INSERT INTO users (id, username, email, password_hash, role)
                 VALUES (1, 'nav_admin', 'nav@example.com', 'unused', 'admin');
                 INSERT INTO posts (id, author_id, title, slug, content_md, content_html, status, published_at, created_at)
                 VALUES
                   (1, 1, '同时间旧 ID', 'tied-a', 'a', '<p>a</p>', 'published', '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z'),
                   (2, 1, '同时间新 ID', 'tied-b', 'b', '<p>b</p>', 'published', '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z'),
                   (3, 1, '空发布时间', 'null-c', 'c', '<p>c</p>', 'published', NULL, '2026-04-01T00:00:00Z'),
                   (4, 1, '最新发布', 'latest-d', 'd', '<p>d</p>', 'published', '2026-06-01T00:00:00Z', '2026-06-01T00:00:00Z');",
            )
            .await;
            crate::cache::invalidate_all_post_caches();

            let expected = vec!["latest-d", "tied-b", "tied-a", "null-c"];
            let listed: Vec<String> = super::super::list::list_published_posts(1, 10)
                .await
                .unwrap()
                .posts
                .into_iter()
                .map(|p| p.slug)
                .collect();
            let archived: Vec<String> = super::super::archive::list_archive_posts(1)
                .await
                .unwrap()
                .posts
                .into_iter()
                .map(|p| p.slug)
                .collect();
            assert_eq!(listed, expected);
            assert_eq!(archived, expected);

            // 从最新沿 prev_post 走到最旧。
            let mut forward = Vec::new();
            let mut cur = Some("latest-d".to_string());
            while let Some(slug) = cur {
                forward.push(slug.clone());
                let post = read_published_post(&slug, false).await.unwrap().unwrap();
                cur = post.prev_post.map(|n| n.slug);
            }
            assert_eq!(forward, expected);

            // 从最旧沿 next_post 走回最新。
            let mut backward = Vec::new();
            let mut cur = Some("null-c".to_string());
            while let Some(slug) = cur {
                backward.push(slug.clone());
                let post = read_published_post(&slug, false).await.unwrap().unwrap();
                cur = post.next_post.map(|n| n.slug);
            }
            backward.reverse();
            assert_eq!(backward, expected);
        });
    }
}
