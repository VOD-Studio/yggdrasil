//! 文章查询公共 SQL 与行映射辅助（server-only）。
//!
//! 集中管理文章列表/详情查询的列清单、标签聚合片断以及跨 Web 与 MCP 复用的
//! 查询函数，消除多处复制的 15 列 `SELECT` 与 `array_agg(t.name)`。

use chrono::{DateTime, Utc};
use tokio_postgres::{Client, Row};

use super::helpers::{row_to_post_full, row_to_post_list_item};
use crate::api::error::AppError;
use crate::models::post::{Post, PostListItem, PostStatus, Tag};

/// 文章列表项（[`PostListItem`]）所需列，带表别名 `p.`。
pub(crate) const POST_LIST_COLS: &str = "p.id, p.author_id, p.title, p.slug, p.summary, p.status, \
    p.published_at, p.created_at, p.updated_at, p.deleted_at, p.cover_image, \
    p.word_count, p.reading_time";

/// 完整文章（[`Post`]）所需列，带表别名 `p.`。
pub(crate) const POST_FULL_COLS: &str = "p.id, p.author_id, p.title, p.slug, p.summary, \
    p.content_md, p.content_html, p.toc_html, p.status, p.published_at, p.created_at, \
    p.updated_at, p.cover_image, p.word_count, p.reading_time";

/// 标准标签数组聚合列。
pub(crate) const POST_TAGS_AGG: &str =
    "COALESCE(array_agg(t.name) FILTER (WHERE t.name IS NOT NULL), '{}') AS tags";

/// 标准 `posts` + `post_tags` + `tags` 左连接子句。
pub(crate) const POST_TAGS_FROM: &str = "FROM posts p \
    LEFT JOIN post_tags pt ON p.id = pt.post_id \
    LEFT JOIN tags t ON pt.tag_id = t.id";

/// 管理端与 MCP 共用的文章分页列表筛选条件。
#[derive(Default)]
pub(crate) struct PostListFilter<'a> {
    /// 指定作者 ID（MCP 令牌按所属作者过滤；后台全站列表为 `None`）。
    pub author_id: Option<i32>,
    /// `true` 查回收站（`deleted_at IS NOT NULL`），`false` 查未删除文章。
    pub trashed: bool,
    /// 已转义并包裹 `%...%` 的标题 `ILIKE` 模式。
    pub title_pattern: Option<String>,
    /// 发布状态精确筛选（`"draft"` / `"published"`）。
    pub status: Option<&'a str>,
    /// 标签名精确筛选。
    pub tag: Option<&'a str>,
}

/// 从 `totals LEFT JOIN page` 单快照查询结果拆出总数和有效行（空页或越界页过滤 `id IS NULL` 占位行）。
pub(crate) fn split_page_rows<T>(
    rows: &[tokio_postgres::Row],
    map: impl Fn(&tokio_postgres::Row) -> T,
) -> (Vec<T>, i64) {
    let total: i64 = rows.first().map_or(0, |r| r.get("total"));
    let items = rows
        .iter()
        .filter(|r| r.get::<_, Option<i32>>("id").is_some())
        .map(map)
        .collect();
    (items, total)
}

/// 按筛选条件分页查询文章列表及总数（后台全量列表、回收站与 MCP 列表共用，单条 SQL 保证同快照）。
pub(crate) async fn list_posts_filtered(
    client: &Client,
    filter: &PostListFilter<'_>,
    page: i32,
    per_page: i32,
) -> Result<(Vec<PostListItem>, i64), AppError> {
    let deleted_cond = if filter.trashed {
        "p.deleted_at IS NOT NULL"
    } else {
        "p.deleted_at IS NULL"
    };
    let order_by = if filter.trashed {
        "p.deleted_at DESC, p.id DESC"
    } else {
        "p.created_at DESC, p.id DESC"
    };
    let where_clause = format!(
        "{deleted_cond}
         AND ($1::int IS NULL OR p.author_id = $1)
         AND ($2::text IS NULL OR p.title ILIKE $2 ESCAPE '\\')
         AND ($3::text IS NULL OR p.status = $3)
         AND ($4::text IS NULL OR EXISTS (
             SELECT 1 FROM post_tags fpt JOIN tags ft ON ft.id = fpt.tag_id
             WHERE fpt.post_id = p.id AND ft.name = $4))"
    );

    let safe_per_page = per_page.max(1);
    let offset = i64::from(page.max(1) - 1) * i64::from(safe_per_page);
    let limit = i64::from(safe_per_page);
    let rows = client
        .query(
            &format!(
                "WITH matched AS (
                     SELECT p.id FROM posts p WHERE {where_clause}
                 ), totals AS (
                     SELECT COUNT(*) AS total FROM matched
                 ), page AS (
                     SELECT {POST_LIST_COLS}, {POST_TAGS_AGG}
                     {POST_TAGS_FROM}
                     JOIN matched m ON m.id = p.id
                     GROUP BY p.id
                     ORDER BY {order_by}
                     LIMIT $5 OFFSET $6
                 )
                 SELECT totals.total, p.*
                 FROM totals
                 LEFT JOIN page p ON true
                 ORDER BY {order_by}"
            ),
            &[
                &filter.author_id,
                &filter.title_pattern,
                &filter.status,
                &filter.tag,
                &limit,
                &offset,
            ],
        )
        .await
        .map_err(AppError::query)?;

    Ok(split_page_rows(&rows, row_to_post_list_item))
}

/// 按 ID 读取单篇未删除文章；`author_id` 为 `Some` 时额外限定原作者（MCP 用）。
pub(crate) async fn fetch_post_by_id(
    client: &Client,
    post_id: i32,
    author_id: Option<i32>,
) -> Result<Option<Post>, AppError> {
    let row = client
        .query_opt(
            &format!(
                "SELECT {POST_FULL_COLS}, {POST_TAGS_AGG}
                 {POST_TAGS_FROM}
                 WHERE p.id = $1 AND ($2::int IS NULL OR p.author_id = $2) AND p.deleted_at IS NULL
                 GROUP BY p.id"
            ),
            &[&post_id, &author_id],
        )
        .await
        .map_err(AppError::query)?;

    match row {
        Some(row) => Ok(Some(row_to_post_full(&row).await?)),
        None => Ok(None),
    }
}

pub(crate) struct EditablePost {
    pub(crate) id: i32,
    pub(crate) title: String,
    pub(crate) slug: String,
    pub(crate) summary: Option<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) cover_image: Option<String>,
    pub(crate) content_md: String,
    pub(crate) status: PostStatus,
    pub(crate) published_at: Option<DateTime<Utc>>,
    pub(crate) updated_at: DateTime<Utc>,
}

/// 写作页只需要 Markdown 和可编辑属性，避免读取或补渲染 HTML。
pub(crate) async fn load_post_for_edit(post_id: i32) -> Result<Option<EditablePost>, AppError> {
    let client = crate::db::pool::get_conn()
        .await
        .map_err(AppError::db_conn)?;
    let row = client
        .query_opt(
            &format!(
                "SELECT p.id, p.title, p.slug, p.summary, p.cover_image, p.content_md,
                        p.status, p.published_at, p.updated_at, {POST_TAGS_AGG}
                 {POST_TAGS_FROM}
                 WHERE p.id = $1 AND p.deleted_at IS NULL
                 GROUP BY p.id"
            ),
            &[&post_id],
        )
        .await
        .map_err(AppError::query)?;
    Ok(row.map(|row| {
        let mut tags: Vec<String> = row.get("tags");
        tags.retain(|tag| !tag.is_empty());
        EditablePost {
            id: row.get("id"),
            title: row.get("title"),
            slug: row.get("slug"),
            summary: row.get("summary"),
            tags,
            cover_image: row.get("cover_image"),
            content_md: row
                .get::<_, Option<String>>("content_md")
                .unwrap_or_default(),
            status: PostStatus::from_str(row.get("status")).unwrap_or(PostStatus::Draft),
            published_at: row.get("published_at"),
            updated_at: row.get("updated_at"),
        }
    }))
}

/// 按 slug 读取单篇未删除文章（不带上下篇导航）。
///
/// `published_only = true` 仅返回已发布文章（MCP `get_post`）；
/// `published_only = false` 包含草稿（后台 `get_post_preview`）。
pub(crate) async fn fetch_post_by_slug(
    client: &Client,
    slug: &str,
    published_only: bool,
) -> Result<Option<Post>, AppError> {
    fetch_post_by_slug_with_markdown(client, slug, published_only, true).await
}

/// 预览只读取渲染结果；旧数据需要补渲染时才读取原文。
pub(crate) async fn fetch_preview_by_slug(
    client: &Client,
    slug: &str,
) -> Result<Option<Post>, AppError> {
    fetch_post_by_slug_with_markdown(client, slug, false, false).await
}

async fn fetch_post_by_slug_with_markdown(
    client: &Client,
    slug: &str,
    published_only: bool,
    include_markdown: bool,
) -> Result<Option<Post>, AppError> {
    let columns = POST_FULL_COLS.replacen(
        "p.content_md,",
        "CASE WHEN $3 OR p.content_html IS NULL OR p.word_count <= 0 OR p.reading_time <= 0
              THEN p.content_md END AS content_md,",
        1,
    );
    let row = client
        .query_opt(
            &format!(
                "SELECT {columns}, {POST_TAGS_AGG}
                 {POST_TAGS_FROM}
                 WHERE p.slug = $1 AND (NOT $2 OR p.status = 'published') AND p.deleted_at IS NULL
                 GROUP BY p.id"
            ),
            &[&slug, &published_only, &include_markdown],
        )
        .await
        .map_err(AppError::query)?;

    match row {
        Some(row) => Ok(Some(row_to_post_full(&row).await?)),
        None => Ok(None),
    }
}

/// 使用 `ILIKE` + `pg_trgm` `word_similarity` 全文搜索已发布文章（Web 与 MCP 共用）。
///
/// 调用方负责先对 `q` 做 trim 与空/超长拦截。
pub(crate) async fn search_published_posts(
    client: &deadpool_postgres::Client,
    q: &str,
    limit: i64,
) -> Result<Vec<PostListItem>, AppError> {
    Ok(search_published_rows(client, q, limit, None)
        .await?
        .iter()
        .map(row_to_post_list_item)
        .collect())
}

/// 静态全文搜索 SQL：配合 `prepare_cached` 避免每次请求重新构造 SQL 与规划。
/// q 标志按字面定位，i 标志忽略大小写；OFFSET 0 让截取起点和长度共用一次定位。
static SEARCH_PUBLISHED_SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        r"SELECT {POST_LIST_COLS},
                ARRAY(SELECT t.name FROM post_tags pt JOIN tags t ON pt.tag_id = t.id
                      WHERE pt.post_id = p.id ORDER BY pt.tag_id) AS tags,
                CASE WHEN hit.pos > 0 THEN
                    substr(p.content_md, greatest(1, hit.pos - $4::int),
                           char_length($2) + least(hit.pos - 1, $4::int) + $4::int)
                END AS body_excerpt
         FROM (
             SELECT id, author_id, title, slug, summary, status, published_at, created_at,
                    updated_at, deleted_at, cover_image, word_count, reading_time,
                    CASE WHEN $4::int IS NOT NULL THEN content_md END AS content_md,
                    word_similarity(search_vocab, $2) AS sml
             FROM posts
             WHERE status = 'published' AND deleted_at IS NULL
               AND search_text ILIKE $1 ESCAPE '\'
             ORDER BY sml DESC, published_at DESC
             LIMIT $3
         ) p
         LEFT JOIN LATERAL (
             SELECT CASE WHEN $4::int IS NOT NULL
                            AND p.title NOT ILIKE $1 ESCAPE '\'
                            AND coalesce(p.summary, '') NOT ILIKE $1 ESCAPE '\'
                         THEN regexp_instr(p.content_md, $2, 1, 1, 0, 'iq')
                    END AS pos
             OFFSET 0
         ) hit ON true
         ORDER BY p.sml DESC, p.published_at DESC"
    )
});

/// 先选出当前页，再为仅命中正文的结果截取有限的 Markdown 上下文。
pub(super) async fn search_published_rows(
    client: &deadpool_postgres::Client,
    q: &str,
    limit: i64,
    body_context: Option<i32>,
) -> Result<Vec<Row>, AppError> {
    // 转义 SQL LIKE 通配符，避免用户输入 % / _ / \ 扩大匹配或触发全表扫。
    let pattern = format!("%{}%", crate::utils::server::escape_like_pattern(q));
    let stmt = client
        .prepare_cached(&SEARCH_PUBLISHED_SQL)
        .await
        .map_err(AppError::query)?;

    client
        .query(&stmt, &[&pattern, &q, &limit, &body_context])
        .await
        .map_err(AppError::query)
}

/// 查询全部标签及其关联的已发布未删除文章数量（Web 与 MCP 共用）。
pub(crate) async fn fetch_all_tags(client: &Client) -> Result<Vec<Tag>, AppError> {
    let rows = client
        .query(
            "SELECT t.id, t.name, COUNT(p.id) AS post_count
             FROM tags t
             LEFT JOIN post_tags pt ON t.id = pt.tag_id
             LEFT JOIN posts p ON pt.post_id = p.id AND p.deleted_at IS NULL AND p.status = 'published'
             GROUP BY t.id, t.name
             ORDER BY t.name",
            &[],
        )
        .await
        .map_err(AppError::query)?;

    Ok(rows
        .iter()
        .map(|r| Tag {
            id: r.get("id"),
            name: r.get("name"),
            post_count: r.get("post_count"),
        })
        .collect())
}
