//! 评论审核状态更新接口：通过、垃圾、删除与批量更新（均需管理员身份）。

use crate::api::comments::types::*;
use crate::api::error::ApiError;

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

admin_endpoint! {
    ApproveComment, "approve_comment", approve_comment_request(headers);
    /// 通过指定评论，同时递归通过其 pending 父评论确保嵌套链可见。
    pub async fn approve_comment(id: i64) -> Result<CommentResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        if !approve_comment_impl(id).await? {
            return Ok(CommentResponse::error(
                "not_found",
                "评论不存在".to_string(),
            ));
        }
        Ok(CommentResponse::ok("已通过".to_string()))
    }
}

admin_endpoint! {
    SpamComment, "spam_comment", spam_comment_request(headers);
    /// 将指定评论标记为垃圾评论。
    pub async fn spam_comment(id: i64) -> Result<CommentResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        spam_comment_impl(id).await?;
        Ok(CommentResponse::ok("已标记为垃圾".to_string()))
    }
}

admin_endpoint! {
    TrashComment, "trash_comment", trash_comment_request(headers);
    /// 将指定评论移入回收站（软删除）。
    pub async fn trash_comment(id: i64) -> Result<CommentResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        trash_comment_impl(id).await?;
        Ok(CommentResponse::ok("已删除".to_string()))
    }
}

admin_endpoint! {
    BatchUpdateCommentStatus, "batch_update_comment_status", batch_update_comment_status_request(headers);
    /// 批量更新评论状态（仅接受 approved / spam / trash）。
    pub async fn batch_update_comment_status(
        ids: Vec<i64>,
        status: String,
    ) -> Result<BatchStatusResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;

        let sql = match status.as_str() {
            "trash" => "UPDATE comments SET status = $1, deleted_at = NOW() WHERE id = ANY($2)",
            "approved" => "UPDATE comments SET status = $1, approved_at = NOW() WHERE id = ANY($2)",
            "spam" => "UPDATE comments SET status = $1 WHERE id = ANY($2)",
            _ => {
                return Ok(BatchStatusResponse {
                    success: false,
                    updated_count: 0,
                    message: "无效的状态".to_string(),
                });
            }
        };

        let client = get_conn().await.map_err(AppError::db_conn)?;
        let result = client
            .execute(sql, &[&status, &ids])
            .await
            .map_err(AppError::query)?;
        crate::tasks::cache_sync::sync_after_write(&client).await;

        Ok(BatchStatusResponse {
            success: true,
            updated_count: result as i64,
            message: format!("已更新 {} 条评论", result),
        })
    }
}

admin_endpoint! {
    RestoreComments, "restore_comments", restore_comments_request(headers);
    /// 从回收站恢复评论：清除软删除并回到待审，由管理员重新决定是否通过。
    pub async fn restore_comments(ids: Vec<i64>) -> Result<BatchStatusResponse, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let restored = client
            .execute(
                "UPDATE comments SET deleted_at = NULL, status = 'pending' \
                 WHERE id = ANY($1) AND deleted_at IS NOT NULL",
                &[&ids],
            )
            .await
            .map_err(AppError::query)?;
        crate::tasks::cache_sync::sync_after_write(&client).await;
        Ok(BatchStatusResponse {
            success: true,
            updated_count: restored as i64,
            message: format!("已恢复 {restored} 条评论，等待审核"),
        })
    }
}

#[cfg(feature = "server")]
async fn exec_comment_update(id: i64, sql: &str) -> Result<bool, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let changed = client.execute(sql, &[&id]).await.map_err(AppError::query)?;
    crate::tasks::cache_sync::sync_after_write(&client).await;
    Ok(changed != 0)
}

/// 通过评论并递归通过其 pending 祖先；评论不存在返回 `Ok(false)`（不鉴权，供 web/MCP 共用）。
#[cfg(feature = "server")]
pub(crate) async fn approve_comment_impl(id: i64) -> Result<bool, AppError> {
    // 同一语句通过目标与待审核祖先，保证整个操作只提交一次。
    exec_comment_update(
        id,
        "WITH RECURSIVE ancestors AS ( \
             SELECT parent_id FROM comments WHERE id = $1 AND deleted_at IS NULL \
             UNION ALL \
             SELECT c.parent_id FROM comments c JOIN ancestors a ON c.id = a.parent_id \
         ) \
         UPDATE comments SET status = 'approved', approved_at = NOW() \
         WHERE (id = $1 AND deleted_at IS NULL) \
            OR (id IN (SELECT parent_id FROM ancestors) AND status = 'pending')",
    )
    .await
}

/// 将评论标记为垃圾；评论不存在返回 `Ok(false)`（不鉴权）。
#[cfg(feature = "server")]
pub(crate) async fn spam_comment_impl(id: i64) -> Result<bool, AppError> {
    exec_comment_update(
        id,
        "UPDATE comments SET status = 'spam' WHERE id = $1 AND deleted_at IS NULL",
    )
    .await
}

/// 将评论移入回收站（软删除）；评论不存在返回 `Ok(false)`（不鉴权）。
#[cfg(feature = "server")]
pub(crate) async fn trash_comment_impl(id: i64) -> Result<bool, AppError> {
    exec_comment_update(
        id,
        "UPDATE comments SET status = 'trash', deleted_at = NOW() WHERE id = $1 AND deleted_at IS NULL",
    )
    .await
}
