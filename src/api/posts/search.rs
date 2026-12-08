//! 文章全文搜索接口。
//!
//! 通过 `ILIKE` 对 search_text 做子串模糊匹配（两侧 `%`），由 posts.search_text 上的
//! trigram GIN 索引（gin_trgm_ops，见 migrations/019）加速；<3 字符的查询 trigram 不足，
//! 可能退回顺序扫，靠 LIMIT 50 与搜索限流兜底。结果按 pg_trgm 的 `word_similarity`
//! 相似度与发布时间降序返回最多 50 篇已发布文章。
//! Axum 提供 `/api/search_posts`，旧浏览器继续调用同一端点。

use crate::api::error::ApiError;
use leptos::prelude::*;

#[cfg(feature = "server")]
use super::queries;
use super::types::PostListResponse;
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::cache;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

/// 搜索已发布文章。
///
/// 空查询直接返回空结果；非空查询使用 `word_similarity` 计算相关度，
/// 并限制返回 50 条记录。结果写入短 TTL 内存缓存以减轻 DB 压力。
#[cfg_attr(not(feature = "server"), server(SearchPosts, endpoint = "search_posts", input = leptos::server_fn::codec::Json))]
pub async fn search_posts(query: String) -> Result<PostListResponse, ApiError> {
    let headers = crate::request_ctx::request_headers();
    search_posts_request(headers.as_ref(), query).await
}

#[cfg(feature = "server")]
pub(crate) async fn search_posts_request(
    headers: Option<&http::HeaderMap>,
    query: String,
) -> Result<PostListResponse, ApiError> {
    use crate::api::rate_limit;

    // 对搜索接口进行严格限流，防止滥用 expensive 查询。
    if let Some(headers) = headers {
        let ip = rate_limit::get_client_ip(headers).await;
        if let Err(_msg) = rate_limit::check_strict_limit(&ip) {
            return Ok(PostListResponse {
                posts: Vec::new(),
                total: 0,
            });
        }
    }

    let q = query.trim();
    if q.is_empty() || q.chars().count() > 200 {
        return Ok(PostListResponse {
            posts: Vec::new(),
            total: 0,
        });
    }

    cache::load_search_results(q, async {
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let posts = queries::search_published_posts(&client, q, 50).await?;
        let total = posts.len() as i64;
        Ok(PostListResponse { posts, total })
    })
    .await
}
