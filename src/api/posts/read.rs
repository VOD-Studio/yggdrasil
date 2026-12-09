//! 文章详情与首页目录预览查询接口。
//!
//! 读取公开文章与首页最新目录。

use crate::api::error::ApiError;
use std::sync::Arc;
use tokio_postgres::types::Type;

use super::helpers::{post_reading_stats, row_to_post_full};
use super::queries::POST_TAGS_FROM;
use super::types::PublicPostResponse;
use super::types::{PostOutline, OUTLINE_PREVIEW_LIMIT};
use crate::api::error::AppError;
use crate::db::pool::get_conn;
use crate::models::share::PostShareCard;
use crate::models::{post::Post, public_post::PublicPost};

/// 生成分享图只需卡片文字。未缓存的旧文章即使没有 HTML，也只在需要时读取源码计算时长。
pub(crate) async fn load_post_share_card(slug: &str) -> Result<Option<PostShareCard>, AppError> {
    let (generation, card) = crate::cache::get_post_share_card(slug).await;
    if card.is_some() {
        return Ok(card);
    }
    let (_, cached) = crate::cache::get_post_by_slug(slug).await;
    let card = match cached {
        Some(post) => Some(PostShareCard::from_public_post(&post)),
        None => read_post_share_card(slug).await?,
    };
    if let Some(card) = &card {
        crate::cache::set_post_share_card(generation, slug, card.clone()).await;
    }
    Ok(card)
}

async fn read_post_share_card(slug: &str) -> Result<Option<PostShareCard>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let row = client
        .query_typed_opt(
            "SELECT title, summary, COALESCE(published_at, created_at) AS date, word_count, reading_time,
                    CASE WHEN word_count <= 0 OR reading_time <= 0 THEN content_md END AS content_md,
                    (SELECT t.name FROM post_tags pt JOIN tags t ON t.id=pt.tag_id
                     WHERE pt.post_id=p.id AND t.name<>'' ORDER BY pt.tag_id LIMIT 1) AS tag
             FROM posts p WHERE slug=$1 AND status='published' AND deleted_at IS NULL",
            &[(&slug, Type::VARCHAR)],
        )
        .await
        .map_err(AppError::query)?;
    Ok(row.map(|row| {
        let content_md: Option<&str> = row.get("content_md");
        let (_, reading_time) = post_reading_stats(&row, content_md.unwrap_or_default());
        PostShareCard::from_fields(
            row.get("title"),
            row.get("summary"),
            row.get("date"),
            reading_time,
            row.get("tag"),
        )
    }))
}

/// 读取公开文章的投影。
pub async fn get_public_post_by_slug(slug: String) -> Result<PublicPostResponse, ApiError> {
    Ok(PublicPostResponse {
        post: load_public_post(&slug).await?.as_deref().cloned(),
    })
}

/// 阅读页直接使用缓存中的正文，不复制整篇文章。
pub(crate) async fn load_public_post(slug: &str) -> Result<Option<Arc<PublicPost>>, ApiError> {
    let (cache_gen, cached) = crate::cache::get_post_by_slug(slug).await;
    if let Some(post) = cached {
        return Ok(Some(post));
    }
    let post = read_published_post(slug)
        .await?
        .map(|post| Arc::new(PublicPost::from(post)));
    if let Some(post) = &post {
        crate::cache::set_post_by_slug(cache_gen, slug, Arc::clone(post)).await;
    }
    Ok(post)
}

async fn read_published_post(slug: &str) -> Result<Option<Post>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;

    // 阅读页只在旧数据缺少渲染结果或阅读统计时读取 Markdown。
    let row = client
        .query_opt(
            &format!(
                "SELECT
                    p.id, p.author_id, p.title, p.slug, p.summary,
                    CASE WHEN p.content_html IS NULL OR p.word_count <= 0 OR p.reading_time <= 0
                         THEN p.content_md END AS content_md,
                    p.content_html, p.toc_html,
                    p.status, p.published_at, p.created_at, p.updated_at, p.cover_image,
                    p.word_count, p.reading_time,
                    COALESCE(array_agg(t.name ORDER BY pt.tag_id) FILTER (WHERE t.name IS NOT NULL), '{{}}') AS tags,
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
            &[&slug],
        )
        .await
        .map_err(AppError::query)?;

    match row {
        Some(row) => Ok(Some(row_to_post_full(&row).await?)),
        None => Ok(None),
    }
}

/// 获取最新一篇已发布文章的目录预览；没有文章或文章没有小节时返回 `None`。
///
/// 排序与 `list_published_posts` 一致，前台再用 slug 核对首篇，防止两次读取之间
/// 有新文章发布造成错配。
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

fn outline_from_toc(slug: String, toc_html: &str) -> Option<PostOutline> {
    let sections = crate::utils::toc::toc_sections(toc_html, OUTLINE_PREVIEW_LIMIT);
    (sections.total > 0).then(|| PostOutline {
        slug,
        total: u32::try_from(sections.total).unwrap_or(u32::MAX),
        headings: sections.headings,
    })
}

#[cfg(test)]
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
    fn share_card_matches_reader_without_stored_html() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db(
                "ygg_mcp_test",
                "TRUNCATE users, tags RESTART IDENTITY CASCADE;
                 INSERT INTO users (id, username, email, password_hash, role)
                 VALUES (1, 'og_admin', 'og@example.com', 'unused', 'admin');
                 INSERT INTO posts (id, author_id, title, slug, content_md, status, created_at)
                 VALUES (1, 1, '带旧正文', 'old-card', '## 你好', 'published', '2026-05-01T00:00:00Z'),
                        (2, 1, '草稿', 'draft-card', '正文', 'draft', '2026-05-01T00:00:00Z');
                 INSERT INTO tags (id, name) VALUES (1, '第一项'), (2, '第二项');
                 INSERT INTO post_tags (post_id, tag_id) VALUES (1, 2), (1, 1);",
            )
            .await;
            crate::cache::invalidate_all_post_caches();
            let card = load_post_share_card("old-card").await.unwrap().unwrap();
            let post = load_public_post("old-card").await.unwrap().unwrap();
            assert_eq!(card, PostShareCard::from_public_post(&post));
            assert!(card.meta.ends_with("第一项"));
            assert!(load_post_share_card("draft-card").await.unwrap().is_none());
            client
                .execute("UPDATE posts SET deleted_at=NOW() WHERE id=1", &[])
                .await
                .unwrap();
            crate::cache::invalidate_all_post_caches();
            assert!(load_post_share_card("old-card").await.unwrap().is_none());
        });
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
                let post = read_published_post(&slug).await.unwrap().unwrap();
                cur = post.prev_post.map(|n| n.slug);
            }
            assert_eq!(forward, expected);

            // 从最旧沿 next_post 走回最新。
            let mut backward = Vec::new();
            let mut cur = Some("null-c".to_string());
            while let Some(slug) = cur {
                backward.push(slug.clone());
                let post = read_published_post(&slug).await.unwrap().unwrap();
                cur = post.next_post.map(|n| n.slug);
            }
            backward.reverse();
            assert_eq!(backward, expected);
        });
    }
}
