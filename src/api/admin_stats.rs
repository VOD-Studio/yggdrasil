//! 后台统计接口：侧栏导航项右侧的数量。

#![allow(clippy::unused_unit, deprecated)]

use crate::api::error::ApiError;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

/// 侧栏数量。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminNavCounts {
    /// 未删除的文章（含草稿）。
    pub posts: i64,
    /// 已登记的素材。
    pub assets: i64,
    /// 待审与已通过的评论，不含垃圾与回收站。
    pub comments: i64,
    /// 待审评论。
    pub pending_comments: i64,
}

admin_endpoint! {
    GetAdminNavCounts, "get_admin_nav_counts", get_admin_nav_counts_request(headers);
    /// 获取侧栏数量。需要 admin 权限。
    pub async fn get_admin_nav_counts() -> Result<AdminNavCounts, ApiError> {
        crate::api::auth::admin_user_request(headers).await?;
        load_admin_nav_counts().await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_admin_nav_counts() -> Result<AdminNavCounts, ApiError> {
    let stats = crate::api::posts::load_post_stats().await?;
    load_admin_nav_counts_for(stats.total).await
}

/// 文章页已经读取文章统计时，复用同一份总数。
#[cfg(feature = "server")]
pub(crate) async fn load_admin_nav_counts_for(posts: i64) -> Result<AdminNavCounts, ApiError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let row = client
        .query_one(
            "SELECT
                    (SELECT COUNT(*) FROM assets) AS assets,
                    (SELECT COUNT(*) FROM comments
                      WHERE deleted_at IS NULL AND status IN ('pending', 'approved')) AS comments",
            &[],
        )
        .await
        .map_err(AppError::query)?;

    let pending_comments = match crate::cache::get_pending_count().await {
        (_, Some(count)) => count,
        (cache_gen, None) => {
            let count: i64 = client
                .query_one(
                    "SELECT COUNT(*) FROM comments WHERE status = 'pending' AND deleted_at IS NULL",
                    &[],
                )
                .await
                .map_err(AppError::query)?
                .get(0);
            crate::cache::set_pending_count(cache_gen, count).await;
            count
        }
    };

    Ok(AdminNavCounts {
        posts,
        assets: row.get("assets"),
        comments: row.get("comments"),
        pending_comments,
    })
}
