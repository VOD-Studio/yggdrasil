//! 回收站操作接口：恢复、彻底删除、批量操作与一键清空。
//!
//! 所有接口需要 admin 权限，提交后同步文章缓存版本。

use crate::api::error::ApiError;

use super::types::CreatePostResponse;
use crate::api::error::AppError;
use crate::api::slug::{finish_slug_write, slug_write_savepoint};
use crate::db::pool::get_conn;

use crate::tasks::cache_sync::sync_after_write;

/// 恢复一篇已删除的文章（将 deleted_at 置空）。
///
/// 若该文章原始 slug 已被其他未删除文章占用，自动追加数字后缀。
pub(crate) async fn restore_post_request(
    headers: Option<&http::HeaderMap>,
    post_id: i32,
) -> Result<CreatePostResponse, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;

    restore_post_impl(post_id, None).await
}

/// 在给定事务内锁定并恢复单篇回收站文章，slug 冲突时自动追加后缀并在并发冲突下重试；不在回收站返回 `Ok(None)`。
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
    let mut retries = 0;
    loop {
        let (sp, candidate) =
            slug_write_savepoint(tx, "post_slug_restore", &current_slug, Some(post_id)).await?;
        let result = sp
            .execute(
                "UPDATE posts SET deleted_at = NULL, slug = $1 WHERE id = $2 AND deleted_at IS NOT NULL",
                &[&candidate, &post_id],
            )
            .await;
        if let Some(updated) = finish_slug_write(sp, result, &mut retries).await? {
            return Ok((updated > 0).then_some(candidate));
        }
    }
}

/// 已鉴权入口共用的恢复逻辑；Some(author_id) 将访问限制到指定作者。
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

/// 彻底删除一篇已删除的文章（物理删除，不可恢复）。
///
/// 注意：仅删除数据库记录，不删除已上传的图片文件。
/// post_tags 关联因外键 ON DELETE CASCADE 自动清理。
pub(crate) async fn purge_post_request(
    headers: Option<&http::HeaderMap>,
    post_id: i32,
) -> Result<CreatePostResponse, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;

    super::types::write_response(
        super::service::act(post_id, None, super::service::PostAction::Purge).await,
        "彻底删除成功",
    )
}

/// 批量恢复文章。
pub(crate) async fn batch_restore_posts_request(
    headers: Option<&http::HeaderMap>,
    post_ids: Vec<i32>,
) -> Result<CreatePostResponse, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;

    if post_ids.is_empty() {
        return Ok(CreatePostResponse::ok_msg("无操作".to_string()));
    }

    let mut ids = post_ids;
    // 按主键升序去重后逐条 FOR UPDATE，避免并发批量恢复以相反顺序加锁引发 AB-BA 死锁。
    ids.sort_unstable();
    ids.dedup();

    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let mut tx = client.transaction().await.map_err(AppError::tx)?;

    let mut restored = 0u64;
    for &id in &ids {
        if restore_one_in_tx(&mut tx, id, None).await?.is_some() {
            restored += 1;
        }
    }

    tx.commit().await.map_err(AppError::tx)?;
    sync_after_write(&client).await;

    Ok(CreatePostResponse::ok_msg(format!("已恢复 {restored} 篇")))
}

/// 批量彻底删除文章。
pub(crate) async fn batch_purge_posts_request(
    headers: Option<&http::HeaderMap>,
    post_ids: Vec<i32>,
) -> Result<CreatePostResponse, ApiError> {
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

/// 清空回收站：彻底删除所有已软删除的文章。
pub(crate) async fn empty_trash_request(
    headers: Option<&http::HeaderMap>,
) -> Result<CreatePostResponse, ApiError> {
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
