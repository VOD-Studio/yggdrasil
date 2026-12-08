//! 评论列表查询接口：后台管理用的评论列表与各状态条数（管理员身份）。

use crate::api::comments::types::*;
use crate::api::error::ApiError;

#[cfg(feature = "server")]
use crate::api::comments::helpers::row_to_admin_comment;
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

admin_endpoint! {
    GetAllComments, "get_all_comments", get_all_comments_request(headers);
    /// 获取全部评论分页列表（支持按状态筛选；未指定状态时返回所有未删除评论）。
    pub async fn get_all_comments(
        page: i32,
        status: Option<String>,
    ) -> Result<AllCommentsResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        Ok(list_admin_comments_impl(page, status).await?)
    }
}

/// 后台评论分页列表与各状态条数（不鉴权，供 web 与 MCP 工具共用）。
#[cfg(feature = "server")]
pub(crate) async fn list_admin_comments_impl(
    page: i32,
    status: Option<String>,
) -> Result<AllCommentsResponse, AppError> {
    load_list(page, status, false)
        .await
        .map(|(_, result)| result)
}

/// 后台页面未指定筛选时优先打开待审，空时打开已通过。
#[cfg(feature = "server")]
pub(crate) async fn load_admin_comments_page(
    page: i32,
    status: Option<String>,
) -> Result<(String, AllCommentsResponse), AppError> {
    let (selected, result) = load_list(page, status, true).await?;
    Ok((selected.unwrap_or_default(), result))
}

#[cfg(feature = "server")]
async fn load_list(
    page: i32,
    status: Option<String>,
    choose_default: bool,
) -> Result<(Option<String>, AllCommentsResponse), AppError> {
    let per_page = 20_i64;
    let offset = i64::from(page.max(1) - 1) * per_page;
    let status = status.filter(|s| !s.is_empty());
    let client = get_conn().await.map_err(AppError::db_conn)?;

    // 状态、总数与列表来自同一语句快照。左连接确保空页也返回计数。
    let rows = client
        .query(
            "WITH counts AS (
                SELECT COUNT(*) FILTER (WHERE deleted_at IS NULL AND status = 'pending') AS pending,
                       COUNT(*) FILTER (WHERE deleted_at IS NULL AND status = 'approved') AS approved,
                       COUNT(*) FILTER (WHERE deleted_at IS NULL AND status = 'spam') AS spam,
                       COUNT(*) FILTER (WHERE deleted_at IS NOT NULL) AS trash,
                       COUNT(*) FILTER (WHERE deleted_at IS NULL) AS alive
                FROM comments
             ), filters AS (
                SELECT counts.*,
                       CASE WHEN $4 AND $1::text IS NULL
                            THEN CASE WHEN pending > 0 THEN 'pending' ELSE 'approved' END
                            ELSE $1 END AS selected
                FROM counts
             )
             SELECT filters.*, page.*
             FROM filters
             LEFT JOIN LATERAL (
                SELECT c.id, c.post_id, c.parent_id, c.depth, c.author_name, c.author_email,
                       c.author_url, c.content_md, c.status, c.created_at,
                       c.user_id, u.display_name AS user_display_name, u.avatar_url AS user_avatar,
                       COALESCE(pu.display_name, pc.author_name) AS parent_author,
                       p.title AS post_title, p.slug AS post_slug
                FROM comments c JOIN posts p ON c.post_id = p.id
                LEFT JOIN users u ON c.user_id = u.id
                LEFT JOIN comments pc ON pc.id = c.parent_id
                LEFT JOIN users pu ON pc.user_id = pu.id
                WHERE CASE WHEN filters.selected = 'trash'
                           THEN c.deleted_at IS NOT NULL
                           ELSE c.deleted_at IS NULL
                                AND (filters.selected IS NULL OR c.status = filters.selected)
                      END
                ORDER BY c.created_at DESC LIMIT $2 OFFSET $3
             ) AS page ON true
             ORDER BY page.created_at DESC",
            &[&status, &per_page, &offset, &choose_default],
        )
        .await
        .map_err(AppError::query)?;

    // 聚合始终有一行，评论为空时 lateral 字段为 NULL。
    let stats = &rows[0];
    let selected: Option<String> = stats.get("selected");
    let counts = CommentCounts {
        pending: stats.get("pending"),
        approved: stats.get("approved"),
        spam: stats.get("spam"),
        trash: stats.get("trash"),
    };
    let total = match selected.as_deref() {
        Some("pending") => counts.pending,
        Some("approved") => counts.approved,
        Some("spam") => counts.spam,
        Some("trash") => counts.trash,
        None => stats.get("alive"),
        Some(_) => 0,
    };
    let comments = rows
        .iter()
        .filter(|row| row.get::<_, Option<i64>>("id").is_some())
        .map(row_to_admin_comment)
        .collect();
    Ok((
        selected,
        AllCommentsResponse {
            comments,
            total,
            counts,
        },
    ))
}
