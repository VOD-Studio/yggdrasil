//! 文章全文搜索接口。
//!
//! 通过 `ILIKE` 对 search_text 做子串模糊匹配（两侧 `%`），由 posts.search_text 上的
//! trigram GIN 索引（gin_trgm_ops，见 migrations/019）加速；<3 字符的查询 trigram 不足，
//! 可能退回顺序扫，靠 LIMIT 50 与搜索限流兜底。结果按 pg_trgm 的 `word_similarity`
//! 相似度与发布时间降序返回最多 50 篇已发布文章。
//! 搜索文档和结果片段共用查询与限流。

use super::helpers::row_to_post_list_item;
use super::queries;
use crate::api::error::{ApiError, AppError};
use crate::cache;
use crate::db::pool::get_conn;
use crate::models::post::PostListItem;

// 数据库多取一些上下文，便于去掉片段周围的 Markdown 标记。
const BODY_CONTEXT: i32 = 80;

#[derive(Clone)]
pub(crate) struct PostSearchHit {
    pub post: PostListItem,
    pub body_excerpt: Option<String>,
}

/// 搜索已发布文章。
///
/// 空查询直接返回空结果；非空查询使用 `word_similarity` 计算相关度，
/// 并限制返回 50 条记录。结果写入短 TTL 内存缓存以减轻 DB 压力。
pub(crate) async fn search_posts_request(
    headers: Option<&http::HeaderMap>,
    query: String,
) -> Result<Vec<PostSearchHit>, ApiError> {
    use crate::api::rate_limit;

    // 对搜索接口进行严格限流，防止滥用 expensive 查询。
    if let Some(headers) = headers {
        let ip = rate_limit::get_client_ip(headers).await;
        if let Err(_msg) = rate_limit::check_strict_limit(&ip) {
            return Ok(Vec::new());
        }
    }

    let q = query.trim();
    if q.is_empty() || q.chars().count() > 200 {
        return Ok(Vec::new());
    }

    cache::load_search_results(q, async {
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let rows = queries::search_published_rows(&client, q, 50, Some(BODY_CONTEXT)).await?;
        Ok(rows
            .iter()
            .map(|row| PostSearchHit {
                post: row_to_post_list_item(row),
                body_excerpt: row.get("body_excerpt"),
            })
            .collect())
    })
    .await
}
