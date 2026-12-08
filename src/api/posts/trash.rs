//! 回收站操作接口：恢复、彻底删除、批量操作与一键清空。
//!
//! 所有接口需要 admin 权限，提交后同步文章缓存版本。
//! Leptos server function，注册在 `/api` 路径下。
//! 仅在 `feature = "server"` 启用的服务端构建中执行数据库操作。

use crate::api::error::ApiError;

use super::types::CreatePostResponse;
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::api::slug::ensure_unique_slug;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

#[cfg(feature = "server")]
use crate::tasks::cache_sync::sync_after_write;

admin_endpoint! {
    RestorePost, "restore_post", restore_post_request(headers);
    /// 恢复一篇已删除的文章（将 deleted_at 置空）。
    ///
    /// 若该文章原始 slug 已被其他未删除文章占用，自动追加数字后缀。
    pub async fn restore_post(post_id: i32) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        restore_post_impl(post_id, None).await
    }
}

/// 在给定事务内锁定并恢复单篇回收站文章，slug 冲突时自动追加后缀并在并发冲突下重试；不在回收站返回 `Ok(None)`。
#[cfg(feature = "server")]
async fn restore_one_in_tx(
    tx: &mut deadpool_postgres::Transaction<'_>,
    post_id: i32,
    author_id: Option<i32>,
) -> Result<Option<String>, AppError> {
    let row = tx
        .query_opt(
            "SELECT slug FROM posts WHERE id = $1 AND deleted_at IS NOT NULL AND ($2::int IS NULL OR author_id = $2) FOR UPDATE",
            &[&post_id, &author_id],
        )
        .await
        .map_err(AppError::query)?;

    let Some(row) = row else {
        return Ok(None);
    };

    let current_slug: String = row.get("slug");
    let mut attempt = 0;
    loop {
        let sp = tx
            .savepoint("post_slug_restore")
            .await
            .map_err(AppError::tx)?;
        let new_slug = ensure_unique_slug(&sp, &current_slug, Some(post_id)).await?;
        match sp
            .execute(
                "UPDATE posts SET deleted_at = NULL, slug = $1 WHERE id = $2 AND deleted_at IS NOT NULL",
                &[&new_slug, &post_id],
            )
            .await
        {
            Ok(n) => {
                sp.commit().await.map_err(AppError::tx)?;
                return Ok((n > 0).then_some(new_slug));
            }
            Err(err)
                if crate::api::slug::is_slug_unique_violation(&err)
                    && attempt + 1 < crate::api::slug::SLUG_RETRY_LIMIT =>
            {
                sp.rollback().await.map_err(AppError::tx)?;
                attempt += 1;
            }
            Err(err) => return Err(AppError::tx(err)),
        }
    }
}

/// 已鉴权入口共用的恢复逻辑；Some(author_id) 将访问限制到指定作者。
#[cfg(feature = "server")]
pub(crate) async fn restore_post_impl(
    post_id: i32,
    author_id: Option<i32>,
) -> Result<CreatePostResponse, ApiError> {
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let mut tx = client.transaction().await.map_err(AppError::tx)?;

    let Some(new_slug) = restore_one_in_tx(&mut tx, post_id, author_id).await? else {
        return Ok(CreatePostResponse::err("文章不在回收站".to_string()));
    };

    tx.commit().await.map_err(AppError::tx)?;
    sync_after_write(&client).await;

    Ok(CreatePostResponse::ok(
        "恢复成功".to_string(),
        post_id,
        new_slug,
    ))
}

admin_endpoint! {
    PurgePost, "purge_post", purge_post_request(headers);
    /// 彻底删除一篇已删除的文章（物理删除，不可恢复）。
    ///
    /// 注意：仅删除数据库记录，不删除已上传的图片文件。
    /// post_tags 关联因外键 ON DELETE CASCADE 自动清理。
    pub async fn purge_post(post_id: i32) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        super::types::write_response(
            super::service::act(post_id, None, super::service::PostAction::Purge).await,
            "彻底删除成功",
        )
    }
}

admin_endpoint! {
    BatchRestorePosts, "batch_restore_posts", batch_restore_posts_request(headers);
    /// 批量恢复文章。
    pub async fn batch_restore_posts(post_ids: Vec<i32>) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        if post_ids.is_empty() {
            return Ok(CreatePostResponse::ok_msg("无操作".to_string()));
        }

        let mut client = get_conn().await.map_err(AppError::db_conn)?;
        let mut tx = client.transaction().await.map_err(AppError::tx)?;

        let mut restored = 0u64;
        for &id in &post_ids {
            if restore_one_in_tx(&mut tx, id, None).await?.is_some() {
                restored += 1;
            }
        }

        tx.commit().await.map_err(AppError::tx)?;
        sync_after_write(&client).await;

        Ok(CreatePostResponse::ok_msg(format!("已恢复 {restored} 篇")))
    }
}

admin_endpoint! {
    BatchPurgePosts, "batch_purge_posts", batch_purge_posts_request(headers);
    /// 批量彻底删除文章。
    pub async fn batch_purge_posts(post_ids: Vec<i32>) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        if post_ids.is_empty() {
            return Ok(CreatePostResponse::ok_msg("无操作".to_string()));
        }

        let client = get_conn().await.map_err(AppError::db_conn)?;
        let total = post_ids.len();
        let result = client
            .execute(
                "DELETE FROM posts WHERE id = ANY($1) AND deleted_at IS NOT NULL",
                &[&post_ids],
            )
            .await
            .map_err(AppError::tx)?;

        sync_after_write(&client).await;

        Ok(CreatePostResponse::ok_msg(format!(
            "已彻底删除 {result}/{total} 篇"
        )))
    }
}

admin_endpoint! {
    EmptyTrash, "empty_trash", empty_trash_request(headers);
    /// 清空回收站：彻底删除所有已软删除的文章。
    pub async fn empty_trash() -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        let client = get_conn().await.map_err(AppError::db_conn)?;
        let result = client
            .execute("DELETE FROM posts WHERE deleted_at IS NOT NULL", &[])
            .await
            .map_err(AppError::tx)?;

        sync_after_write(&client).await;

        Ok(CreatePostResponse::ok_msg(format!(
            "已清空回收站（{result} 篇）"
        )))
    }
}
