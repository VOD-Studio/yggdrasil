//! 发表评论接口。
//!
//! 匿名评论默认进入 pending 等待审核；有效会话的登录用户直发 approved
//! （身份字段取自 users 表，跳过昵称/邮箱/网址校验与蜜罐）。

use crate::api::comments::types::*;
use crate::api::error::ApiError;
use leptos::prelude::*;

#[cfg(feature = "server")]
use crate::api::auth::get_user_by_token;
#[cfg(feature = "server")]
use crate::api::comments::helpers::{
    compute_content_hash, validate_comment_content, validate_comment_email,
    validate_comment_honeypot, validate_comment_name, validate_comment_url,
};
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::auth::session::session_from_headers;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

/// 创建一条新评论。
#[cfg_attr(not(feature = "server"), server(CreateComment, endpoint = "create_comment", input = leptos::server_fn::codec::Json))]
pub async fn create_comment(
    post_id: i32,
    parent_id: Option<i64>,
    author_name: String,
    author_email: String,
    author_url: Option<String>,
    content_md: String,
    honeypot: String,
) -> Result<CommentResponse, ApiError> {
    let headers = crate::request_ctx::request_headers();
    create_comment_request(
        headers.as_ref(),
        CreateComment {
            post_id,
            parent_id,
            author_name,
            author_email,
            author_url,
            content_md,
            honeypot,
        },
    )
    .await
}

#[cfg(feature = "server")]
#[derive(serde::Deserialize)]
pub(crate) struct CreateComment {
    post_id: i32,
    parent_id: Option<i64>,
    author_name: String,
    author_email: String,
    author_url: Option<String>,
    content_md: String,
    honeypot: String,
}

#[cfg(feature = "server")]
pub(crate) async fn create_comment_request(
    headers: Option<&http::HeaderMap>,
    CreateComment {
        post_id,
        parent_id,
        author_name,
        author_email,
        author_url,
        content_md,
        honeypot,
    }: CreateComment,
) -> Result<CommentResponse, ApiError> {
    let ip_address = if let Some(headers) = headers {
        let ip = crate::api::rate_limit::get_client_ip(headers).await;
        if let Err(msg) = crate::api::rate_limit::check_comment_limit(&ip) {
            return Ok(CommentResponse::error("rate_limited", msg));
        }
        Some(ip)
    } else {
        None
    };

    let session_user = match headers.and_then(session_from_headers) {
        Some(token) => get_user_by_token(token).await?,
        None => None,
    };

    if session_user.is_none() {
        if let Err(e) = validate_comment_honeypot(&honeypot) {
            return Ok(CommentResponse::error("spam_detected", e));
        }
        if let Err(e) = validate_comment_name(&author_name) {
            return Ok(CommentResponse::error("invalid_input", e));
        }
        if let Err(e) = validate_comment_email(&author_email) {
            return Ok(CommentResponse::error("invalid_input", e));
        }
        if let Some(url) = &author_url {
            if let Err(e) = validate_comment_url(url) {
                return Ok(CommentResponse::error("invalid_input", e));
            }
        }
    }
    if let Err(e) = validate_comment_content(&content_md) {
        return Ok(CommentResponse::error("invalid_input", e));
    }

    let mut client = get_conn().await.map_err(AppError::db_conn)?;

    let post_row = client
        .query_opt(
            "SELECT status, deleted_at FROM posts WHERE id = $1",
            &[&post_id],
        )
        .await
        .map_err(AppError::query)?;

    match post_row {
        Some(row)
            if row.get::<_, String>("status") == "published"
                && row
                    .get::<_, Option<chrono::DateTime<chrono::Utc>>>("deleted_at")
                    .is_none() => {}
        _ => {
            return Ok(CommentResponse::error(
                "post_not_found",
                "文章不存在".to_string(),
            ));
        }
    }

    let mut depth: i32 = 0;
    if let Some(pid) = parent_id {
        let Some(row) = client
            .query_opt(
                "SELECT post_id, status, depth FROM comments WHERE id = $1 AND deleted_at IS NULL",
                &[&pid],
            )
            .await
            .map_err(AppError::query)?
        else {
            return Ok(CommentResponse::error(
                "parent_not_found",
                "父评论不存在".to_string(),
            ));
        };

        let parent_post_id: i32 = row.get("post_id");
        let parent_status: String = row.get("status");
        let parent_depth: i32 = row.get("depth");

        if parent_post_id != post_id {
            return Ok(CommentResponse::error(
                "parent_not_found",
                "父评论不存在".to_string(),
            ));
        }
        if parent_status != "approved" {
            return Ok(CommentResponse::error(
                "parent_not_approved",
                "父评论未通过审核".to_string(),
            ));
        }

        depth = parent_depth + 1;
        if depth > 20 {
            return Ok(CommentResponse::error(
                "too_deep",
                "评论嵌套层级过深".to_string(),
            ));
        }
    }

    // 查重哈希的作者键对登录用户用稳定 "user:<id>"（改名不影响查重）。
    let (final_name, final_email, final_url, user_id) = match &session_user {
        Some(u) => (
            u.display_name.clone().unwrap_or_else(|| u.username.clone()),
            u.email.clone(),
            None,
            Some(u.id),
        ),
        None => (author_name, author_email, author_url, None),
    };
    let author_key = match user_id {
        Some(id) => format!("user:{id}"),
        None => final_name.clone(),
    };

    let content_hash = compute_content_hash(post_id, parent_id, &author_key, &content_md);

    // Markdown 渲染（syntect + KaTeX）属 CPU 密集任务，移入阻塞线程池。
    let (content_md, content_html) = tokio::task::spawn_blocking(move || {
        let html = crate::api::comments::markdown::render_comment_markdown(&content_md);
        (content_md, html)
    })
    .await
    .map_err(|_| AppError::Internal("Markdown 渲染任务失败"))?;
    let asset_paths = crate::api::posts::helpers::extract_asset_paths(&content_html, None);
    let author_name_safe = crate::utils::html::escape_html(final_name.trim());
    let author_url_safe = final_url
        .as_ref()
        .map(|u| crate::utils::html::escape_html(u.trim()))
        .filter(|u| !u.is_empty());
    let user_agent = headers.and_then(|headers| {
        headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
    });

    // 事务级 advisory lock 串行化相同内容的并发提交，防止 Read Committed 下重复写入。
    let lock_key: i64 = i64::from_str_radix(&content_hash[..16], 16).unwrap_or(0);

    let tx = client.transaction().await.map_err(AppError::query)?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&lock_key])
        .await
        .map_err(AppError::query)?;

    let dup: Option<i64> = tx
        .query_opt(
            "SELECT id FROM comments WHERE post_id = $1 AND content_hash = $2 AND created_at > NOW() - INTERVAL '5 minutes'",
            &[&post_id, &content_hash],
        )
        .await
        .map_err(AppError::query)?
        .map(|r| r.get(0));

    if dup.is_some() {
        tx.rollback().await.ok();
        return Ok(CommentResponse::error(
            "duplicate",
            "请勿重复提交".to_string(),
        ));
    }

    // 锁定正文引用的素材；任一缺失则拒绝，避免写入指向已删素材的评论。
    let locked = crate::api::assets::refs::lock_assets_by_path(&tx, &asset_paths).await?;
    if locked.missing {
        tx.rollback().await.ok();
        return Ok(CommentResponse::error(
            "missing_asset",
            crate::api::assets::refs::MISSING_COMMENT_ASSET.to_string(),
        ));
    }

    let initial_status: &str = if session_user.is_some() {
        "approved"
    } else {
        "pending"
    };
    let approved_at: Option<chrono::DateTime<chrono::Utc>> =
        session_user.is_some().then(chrono::Utc::now);

    let row = tx
        .query_one(
            "INSERT INTO comments \
             (post_id, parent_id, depth, author_name, author_email, author_url, \
              content_md, content_html, content_hash, status, ip_address, user_agent, \
              user_id, approved_at) \
              VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) \
              RETURNING id",
            &[
                &post_id,
                &parent_id,
                &depth,
                &author_name_safe,
                &final_email.trim(),
                &author_url_safe,
                &content_md,
                &content_html,
                &content_hash,
                &initial_status,
                &ip_address,
                &user_agent,
                &user_id,
                &approved_at,
            ],
        )
        .await
        .map_err(AppError::query)?;

    let comment_id: i64 = row.get(0);
    crate::api::assets::refs::insert_comment_refs(&tx, comment_id, &locked.ids).await?;
    tx.commit().await.map_err(AppError::query)?;

    let avatar_url = match &session_user {
        Some(u) => u
            .avatar_url
            .clone()
            .unwrap_or_else(|| crate::api::comments::helpers::gravatar_url(&u.email)),
        None => crate::api::comments::helpers::gravatar_url(&final_email),
    };

    crate::tasks::cache_sync::sync_after_write(&client).await;

    let message = if session_user.is_some() {
        "评论已发布"
    } else {
        "评论已提交，等待审核"
    };

    Ok(CommentResponse::created(
        message.to_string(),
        comment_id,
        avatar_url,
        depth,
    ))
}
