//! 文章列表与标签查询接口。
//!
//! 提供已发布文章分页、管理员全量列表、回收站列表、按标签筛选及标签云聚合，
//! 公开读接口均通过缓存层减少重复数据库访问。
//! Leptos server function，注册在 `/api` 路径下。

use crate::api::error::ApiError;
use leptos::prelude::*;

#[cfg(feature = "server")]
use super::helpers::row_to_post_list_item;
#[cfg(feature = "server")]
use super::queries::{self, PostListFilter, POST_LIST_COLS};
use super::types::{AdminPostQuery, PostListResponse, TagListResponse};
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

/// 单页允许的最大文章数。
///
/// 公开的 `list_published_posts` 接口无需认证，若不对 `per_page` 设上限，
/// 攻击者可传入巨大值迫使数据库扫描并实例化超大 Vec，造成内存放大与拒绝服务。
#[cfg(feature = "server")]
const MAX_PER_PAGE: i32 = 50;

/// 允许的最大页码。
///
/// `page` 无上限时，攻击者可用海量不同 `page` 值撑大缓存键空间（缓存污染），
/// 并触发无意义的超大 `OFFSET` 扫描。10_000 对任何实际博客都足够宽裕
/// （配合 `MAX_PER_PAGE` 最多覆盖 50 万篇文章），同时把缓存键空间限制在有限范围。
#[cfg(feature = "server")]
const MAX_PAGE: i32 = 10_000;

/// 将分页参数钳制到安全范围：页码 1–`MAX_PAGE`，每页 1–`MAX_PER_PAGE`。
///
/// 注意：返回值必须同时用于缓存键与 SQL 查询，避免同一逻辑页落入不同缓存条目。
#[cfg(feature = "server")]
fn clamp_pagination(page: i32, per_page: i32) -> (i32, i32) {
    (page.clamp(1, MAX_PAGE), per_page.clamp(1, MAX_PER_PAGE))
}

/// 获取已发布文章分页列表。
///
/// 优先命中缓存；未命中时在单条 SQL 内同时获取总数与分页记录，保证列表与总数同快照。
#[cfg(feature = "server")]
pub async fn list_published_posts(page: i32, per_page: i32) -> Result<PostListResponse, ApiError> {
    // 钳制分页参数，防止无认证调用方请求超大每页数量导致内存放大 / DoS。
    let (page, per_page) = clamp_pagination(page, per_page);

    let cache_key = crate::cache::CacheKey::PublishedPosts { page, per_page };
    let (cache_gen, cached) = crate::cache::get_post_list(&cache_key).await;
    if let Some((cached_posts, cached_total)) = cached {
        return Ok(PostListResponse {
            posts: cached_posts,
            total: cached_total,
        });
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;

    let limit = i64::from(per_page);
    let offset = i64::from(page - 1) * limit;
    let rows = client
        .query(
            &format!(
                "WITH totals AS (
                     SELECT COUNT(*) AS total FROM posts
                     WHERE status = 'published' AND deleted_at IS NULL
                 ), page AS (
                     SELECT {POST_LIST_COLS},
                            ARRAY(SELECT t.name FROM post_tags pt JOIN tags t ON t.id = pt.tag_id
                                  WHERE pt.post_id = p.id ORDER BY pt.tag_id) AS tags
                     FROM posts p
                     WHERE p.status = 'published' AND p.deleted_at IS NULL
                     ORDER BY COALESCE(p.published_at, p.created_at) DESC, p.id DESC
                     LIMIT $1 OFFSET $2
                 )
                 SELECT totals.total, p.*
                 FROM totals
                 LEFT JOIN page p ON true
                 ORDER BY COALESCE(p.published_at, p.created_at) DESC, p.id DESC"
            ),
            &[&limit, &offset],
        )
        .await
        .map_err(AppError::query)?;

    let (posts, total) = queries::split_page_rows(&rows, row_to_post_list_item);

    crate::cache::set_post_list(cache_gen, &cache_key, posts.clone(), total).await;
    Ok(PostListResponse { posts, total })
}

admin_endpoint! {
    ListPosts, "list_posts", list_posts_request(headers);
    /// 获取后台文章列表（含草稿，不含回收站），按创建时间倒序。
    ///
    /// 需要 admin 权限；可按标题子串、发布状态与标签筛选，不走缓存。
    pub async fn list_posts(
        page: i32,
        per_page: i32,
        query: AdminPostQuery,
    ) -> Result<PostListResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        load_admin_posts(page, per_page, query).await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_admin_posts(
    page: i32,
    per_page: i32,
    query: AdminPostQuery,
) -> Result<PostListResponse, ApiError> {
    let (page, per_page) = clamp_pagination(page, per_page);
    let client = get_conn().await.map_err(AppError::db_conn)?;

    // 标题搜索词：trim 后为空视为不搜索；限长 200 字符并转义 LIKE 通配符。
    let title_pattern: Option<String> = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let truncated: String = s.chars().take(200).collect();
            format!(
                "%{}%",
                crate::utils::server::escape_like_pattern(&truncated)
            )
        });
    let filter = PostListFilter {
        title_pattern,
        status: query.status.as_ref().map(|s| s.as_str()),
        tag: query.tag.as_deref().filter(|t| !t.is_empty()),
        ..Default::default()
    };

    let (posts, total) = queries::list_posts_filtered(&client, &filter, page, per_page).await?;
    Ok(PostListResponse { posts, total })
}

admin_endpoint! {
    ListDeletedPosts, "list_deleted_posts", list_deleted_posts_request(headers);
    /// 获取回收站中已软删除的文章列表。
    ///
    /// 需要 admin 权限；按删除时间降序，不走缓存。
    pub async fn list_deleted_posts(page: i32, per_page: i32) -> Result<PostListResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        load_deleted_posts(page, per_page).await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_deleted_posts(
    page: i32,
    per_page: i32,
) -> Result<PostListResponse, ApiError> {
    let (page, per_page) = clamp_pagination(page, per_page);
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let filter = PostListFilter {
        trashed: true,
        ..Default::default()
    };
    let (posts, total) = queries::list_posts_filtered(&client, &filter, page, per_page).await?;
    Ok(PostListResponse { posts, total })
}

/// 获取指定标签下的全部已发布文章（上限 200），用于无分页 UI 的标签详情页。
/// 结果缓存于按标签的键空间。
#[cfg(feature = "server")]
pub async fn get_posts_by_tag(tag_name: String) -> Result<PostListResponse, ApiError> {
    let (cache_gen, cached) = crate::cache::get_posts_by_tag(&tag_name).await;
    if let Some((cached_posts, cached_total)) = cached {
        return Ok(PostListResponse {
            posts: cached_posts,
            total: cached_total,
        });
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;
    // 单条 SQL 同时返回真实总数（即使被 LIMIT 200 截断）与列表行，保证同快照。
    let rows = client
        .query(
            &format!(
                "WITH matched AS (
                     SELECT p.id
                     FROM posts p
                     JOIN post_tags pt ON p.id = pt.post_id
                     JOIN tags t ON pt.tag_id = t.id
                     WHERE t.name = $1 AND p.status = 'published' AND p.deleted_at IS NULL
                 ), totals AS (
                     SELECT COUNT(*) AS total FROM matched
                 ), page AS (
                     SELECT {POST_LIST_COLS},
                            ARRAY(SELECT t2.name FROM post_tags pt2 JOIN tags t2 ON t2.id = pt2.tag_id
                                  WHERE pt2.post_id = p.id ORDER BY pt2.tag_id) AS tags
                     FROM posts p
                     JOIN matched m ON m.id = p.id
                     ORDER BY COALESCE(p.published_at, p.created_at) DESC, p.id DESC
                     LIMIT 200
                 )
                 SELECT totals.total, p.*
                 FROM totals
                 LEFT JOIN page p ON true
                 ORDER BY COALESCE(p.published_at, p.created_at) DESC, p.id DESC"
            ),
            &[&tag_name],
        )
        .await
        .map_err(AppError::query)?;

    let (posts, total) = queries::split_page_rows(&rows, row_to_post_list_item);

    crate::cache::set_posts_by_tag(cache_gen, &tag_name, posts.clone(), total).await;
    Ok(PostListResponse { posts, total })
}

/// 获取全部标签列表及其关联的已发布文章数量，按标签名升序排列（优先命中缓存）。
#[cfg_attr(not(feature = "server"), server(ListTags, endpoint = "list_tags", input = leptos::server_fn::codec::Json))]
pub async fn list_tags() -> Result<TagListResponse, ApiError> {
    let (cache_gen, cached) = crate::cache::get_tag_list().await;
    if let Some(cached) = cached {
        return Ok(TagListResponse { tags: cached });
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;
    let tags = queries::fetch_all_tags(&client).await?;

    crate::cache::set_tag_list(cache_gen, tags.clone()).await;
    Ok(TagListResponse { tags })
}

/// 公开标签按已发布文章数排序，篇数相同则按名称排列。
#[cfg(feature = "server")]
pub(crate) async fn list_public_tags() -> Result<TagListResponse, ApiError> {
    let response = list_tags().await?;
    Ok(TagListResponse {
        tags: ranked_tags(response.tags),
    })
}

#[cfg(feature = "server")]
fn ranked_tags(mut tags: Vec<crate::models::post::Tag>) -> Vec<crate::models::post::Tag> {
    tags.retain(|tag| tag.post_count > 0);
    tags.sort_by(|a, b| {
        b.post_count
            .cmp(&a.post_count)
            .then_with(|| a.name.cmp(&b.name))
    });
    tags
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn ranks_tags_by_count_and_drops_empty_ones() {
        let tags = [("Go", 4), ("Rust", 16), ("草稿", 0), ("CSS", 4)]
            .into_iter()
            .enumerate()
            .map(|(id, (name, post_count))| crate::models::post::Tag {
                id: id as i32,
                name: name.to_owned(),
                post_count,
            })
            .collect();
        let ranked = ranked_tags(tags);
        let names: Vec<_> = ranked.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["Rust", "CSS", "Go"]);
    }

    #[test]
    fn clamp_pagination_keeps_valid_values() {
        assert_eq!(clamp_pagination(1, 10), (1, 10));
        assert_eq!(clamp_pagination(3, 20), (3, 20));
    }

    #[test]
    fn clamp_pagination_clamps_oversized_per_page() {
        // 攻击者传入超大 per_page 必须被压回上限，避免内存放大 / DoS。
        assert_eq!(clamp_pagination(1, 1_000_000_000), (1, MAX_PER_PAGE));
        assert_eq!(clamp_pagination(2, 51), (2, MAX_PER_PAGE));
    }

    #[test]
    fn clamp_pagination_clamps_non_positive() {
        assert_eq!(clamp_pagination(0, 10), (1, 10));
        assert_eq!(clamp_pagination(-5, 10), (1, 10));
        assert_eq!(clamp_pagination(1, 0), (1, 1));
        assert_eq!(clamp_pagination(1, -100), (1, 1));
    }

    #[test]
    fn clamp_pagination_clamps_oversized_page() {
        // 巨大 page 必须被压回上限，避免无界 OFFSET 扫描与缓存键扇出。
        assert_eq!(clamp_pagination(i32::MAX, 10), (MAX_PAGE, 10));
        assert_eq!(clamp_pagination(MAX_PAGE + 1, 10), (MAX_PAGE, 10));
    }

    #[test]
    fn clamp_pagination_max_page_boundary() {
        assert_eq!(clamp_pagination(MAX_PAGE, 10), (MAX_PAGE, 10));
        assert_eq!(clamp_pagination(MAX_PAGE - 1, 10), (MAX_PAGE - 1, 10));
    }

    #[test]
    fn clamp_pagination_max_per_page_boundary() {
        assert_eq!(clamp_pagination(1, MAX_PER_PAGE), (1, MAX_PER_PAGE));
        assert_eq!(clamp_pagination(1, MAX_PER_PAGE - 1), (1, MAX_PER_PAGE - 1));
    }

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn single_snapshot_pagination_handles_empty_and_out_of_range_pages() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db(
                "ygg_mcp_test",
                "TRUNCATE users, tags RESTART IDENTITY CASCADE;
                 INSERT INTO users (id, username, email, password_hash, role)
                 VALUES (1, 'page_admin', 'page@example.com', 'unused', 'admin');",
            )
            .await;
            crate::cache::invalidate_all_post_caches();

            let empty_list = list_published_posts(1, 10).await.unwrap();
            assert_eq!((empty_list.posts.len(), empty_list.total), (0, 0));
            let empty_archive = super::super::archive::list_archive_posts(1).await.unwrap();
            assert_eq!((empty_archive.posts.len(), empty_archive.total), (0, 0));
            let empty_tag = get_posts_by_tag("missing".into()).await.unwrap();
            assert_eq!((empty_tag.posts.len(), empty_tag.total), (0, 0));

            client
                .batch_execute(
                    "INSERT INTO posts (id, author_id, title, slug, content_md, content_html, status, published_at)
                     VALUES
                       (1, 1, '一篇', 'p1', 'a', '<p>a</p>', 'published', '2026-05-01T00:00:00Z'),
                       (2, 1, '二篇', 'p2', 'b', '<p>b</p>', 'published', '2026-05-02T00:00:00Z');
                     INSERT INTO tags (id, name) VALUES (1, 'rust');
                     INSERT INTO post_tags (post_id, tag_id) VALUES (1, 1), (2, 1);",
                )
                .await
                .unwrap();
            crate::cache::invalidate_all_post_caches();

            let page1 = list_published_posts(1, 1).await.unwrap();
            assert_eq!((page1.posts.len(), page1.total), (1, 2));
            let beyond = list_published_posts(5, 10).await.unwrap();
            assert_eq!((beyond.posts.len(), beyond.total), (0, 2));

            let archive_beyond = super::super::archive::list_archive_posts(3).await.unwrap();
            assert_eq!((archive_beyond.posts.len(), archive_beyond.total), (0, 2));

            let tagged = get_posts_by_tag("rust".into()).await.unwrap();
            assert_eq!((tagged.posts.len(), tagged.total), (2, 2));
            assert_eq!(tagged.posts[0].slug, "p2");
            assert_eq!(tagged.posts[1].slug, "p1");

            let (filtered_beyond, filtered_total) =
                queries::list_posts_filtered(&client, &PostListFilter::default(), 5, 10)
                    .await
                    .unwrap();
            assert_eq!((filtered_beyond.len(), filtered_total), (0, 2));
        });
    }
}
