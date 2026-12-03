//! MCP 读作用域工具组（知识库）。
//!
//! 三个 `read` 作用域工具，均经 `Extension<http::request::Parts>` 读取鉴权中间件
//! 注入的 `McpPrincipal`，校验 `scope.grants(TokenScope::Read)`：
//! - `search_posts`：pg_trgm 模糊搜索已发布文章；
//! - `get_post`：按 slug 取单篇已发布文章全文；
//! - `list_tags`：标签 + 关联已发布文章数。
//!
//! 本模块复用 `crate::api::posts::queries` 共享查询；`server.rs` 将 `read_router()`
//! 合并进复合 `ServerHandler`。

use rmcp::handler::server::tool::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{schemars, tool, tool_router, ErrorData as McpError};
use serde::Deserialize;

use super::common::{internal, ok_json, require_scope};
use crate::api::posts::queries;
use crate::db::pool::get_conn;
use crate::models::mcp_token::TokenScope;

#[tool_router(router = read_router, vis = "pub")]
impl crate::mcp::server::YggMcpServer {
    /// 全文搜索已发布文章（知识库）。返回标题/slug/摘要/标签。
    #[tool(
        description = "全文搜索已发布文章，作为知识库。返回标题/slug/摘要/标签与匹配 URL。要求 read 作用域。"
    )]
    async fn search_posts(
        &self,
        Parameters(SearchPostsParams { query, limit }): Parameters<SearchPostsParams>,
        Extension(parts): Extension<http::request::Parts>,
    ) -> Result<CallToolResult, McpError> {
        require_scope(&parts, "search_posts", TokenScope::Read)?;

        let hits = search_published(&query, limit.unwrap_or(50))
            .await
            .map_err(|e| internal(e, "search_posts failed"))?;
        ok_json(hits)
    }

    /// 按 slug 取单篇已发布文章（草稿对 read 不可见）。
    #[tool(
        description = "按 slug 读取单篇已发布文章全文（标题/摘要/Markdown 正文/标签/时间）。草稿不可见。要求 read 作用域。"
    )]
    async fn get_post(
        &self,
        Parameters(GetPostParams { slug }): Parameters<GetPostParams>,
        Extension(parts): Extension<http::request::Parts>,
    ) -> Result<CallToolResult, McpError> {
        require_scope(&parts, "get_post", TokenScope::Read)?;

        let post = get_published_by_slug(&slug)
            .await
            .map_err(|e| internal(e, "get_post failed"))?;
        ok_json(post)
    }

    /// 列出全部标签 + 各自关联的已发布文章数。
    #[tool(description = "列出全部标签及其关联的已发布文章数量。要求 read 作用域。")]
    async fn list_tags(
        &self,
        Extension(parts): Extension<http::request::Parts>,
    ) -> Result<CallToolResult, McpError> {
        require_scope(&parts, "list_tags", TokenScope::Read)?;

        let tags = list_all_tags()
            .await
            .map_err(|e| internal(e, "list_tags failed"))?;
        ok_json(tags)
    }
}

// ── 参数 DTO ───────────────────────────────────────────────────────────────

/// `search_posts` 入参。
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchPostsParams {
    /// 搜索关键词（SQL 通配符会被转义；空串返回空结果）。
    pub query: String,
    /// 最多返回条数（1–50，默认 50）。
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `get_post` 入参。
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetPostParams {
    /// 文章 slug。
    pub slug: String,
}

// ── 输出 DTO ───────────────────────────────────────────────────────────────

/// `search_posts` 命中项（精简，不含正文）。
#[derive(Debug, serde::Serialize)]
pub struct SearchHit {
    pub id: i32,
    pub title: String,
    pub slug: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    /// 站内文章 URL（`/post/{slug}`），便于客户端/LLM 引用。
    pub url: String,
}

/// `get_post` 返回的单篇已发布文章（含正文）。
#[derive(Debug, serde::Serialize)]
pub struct PostResource {
    pub id: i32,
    pub title: String,
    pub slug: String,
    pub summary: Option<String>,
    pub content_md: String,
    pub tags: Vec<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub published_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 站内文章 URL。
    pub url: String,
}

/// `list_tags` 返回的标签项。
#[derive(Debug, serde::Serialize)]
pub struct TagCount {
    pub id: i32,
    pub name: String,
    pub post_count: i64,
}

// ── DB 访问（复用 api::posts::queries） ─────────────────────────────────────

/// 站内文章 URL：`/post/{slug}`（MCP 不知晓外部域名，给相对路径；客户端可拼接 APP_BASE_URL）。
fn post_url(slug: &str) -> String {
    format!("/post/{slug}")
}

/// 与 `src/api/posts/search.rs` 共用查询的 pg_trgm word_similarity 搜索。
///
/// 仅返回 `status='published' AND deleted_at IS NULL` 的文章。
pub async fn search_published(query: &str, limit: u32) -> Result<Vec<SearchHit>, String> {
    let q = query.trim();
    if q.is_empty() || q.chars().count() > 200 {
        return Ok(Vec::new());
    }
    // 钳制 limit 到 [1,50]（与 web 端 search 的硬上限一致）。
    let limit = i64::from(limit.clamp(1, 50));

    let client = get_conn().await.map_err(|e| format!("db conn: {e}"))?;
    let posts = queries::search_published_posts(&client, q, limit)
        .await
        .map_err(|e| format!("query: {e:?}"))?;

    Ok(posts
        .into_iter()
        .map(|p| SearchHit {
            id: p.id,
            title: p.title,
            url: post_url(&p.slug),
            slug: p.slug,
            summary: p.summary,
            tags: p.tags,
        })
        .collect())
}

/// 按 slug 取单篇已发布文章（草稿/已删除返回 None）。
pub async fn get_published_by_slug(slug: &str) -> Result<Option<PostResource>, String> {
    let client = get_conn().await.map_err(|e| format!("db conn: {e}"))?;
    let post = queries::fetch_post_by_slug(&client, slug, true)
        .await
        .map_err(|e| format!("query: {e:?}"))?;

    Ok(post.map(|p| PostResource {
        id: p.id,
        title: p.title,
        url: post_url(&p.slug),
        slug: p.slug,
        summary: p.summary,
        content_md: p.content_md,
        tags: p.tags,
        created_at: p.created_at,
        published_at: p.published_at,
    }))
}

/// 全部标签 + 各自关联的已发布文章数（复用 `api::posts::queries::fetch_all_tags`）。
pub async fn list_all_tags() -> Result<Vec<TagCount>, String> {
    let client = get_conn().await.map_err(|e| format!("db conn: {e}"))?;
    let tags = queries::fetch_all_tags(&client)
        .await
        .map_err(|e| format!("query: {e:?}"))?;

    Ok(tags
        .into_iter()
        .map(|t| TagCount {
            id: t.id,
            name: t.name,
            post_count: t.post_count,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_url_format() {
        assert_eq!(post_url("hello"), "/post/hello");
        assert_eq!(post_url("a-b_c"), "/post/a-b_c");
    }

    #[test]
    fn search_published_empty_query_returns_empty() {
        // 纯逻辑：空/超长查询直接返回空，不发 DB。
        // 用一个 fake runtime 验证 early-return（不连库）。
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let empty = rt.block_on(search_published("", 10)).expect("empty ok");
        assert!(empty.is_empty());
        let spaces = rt.block_on(search_published("   ", 10)).expect("spaces ok");
        assert!(spaces.is_empty());
        let long: String = "x".repeat(201);
        let long_hit = rt.block_on(search_published(&long, 10)).expect("long ok");
        assert!(long_hit.is_empty());
    }

    #[test]
    fn limit_is_clamped_in_signature_not_query() {
        // limit 钳制发生在 DB 调用前；这里只验证 clamp 算术（不触发 DB）。
        assert_eq!(0u32.clamp(1, 50), 1);
        assert_eq!(51u32.clamp(1, 50), 50);
        assert_eq!(10u32.clamp(1, 50), 10);
    }
}
