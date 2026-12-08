//! 评论审核状态批量查询，供前端轮询刚提交评论的审核状态。

use crate::api::error::ApiError;

use crate::api::error::AppError;
use crate::db::pool::get_conn;

/// 单个评论的待审核状态结果。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PendingStatusItem {
    /// 评论 id。
    pub id: i64,
    /// 当前状态：approved / pending / rejected / spam / trash / gone。
    pub status: String,
}

#[cfg(test)]
pub(crate) async fn check_pending_status(
    ids: Vec<i64>,
) -> Result<Vec<PendingStatusItem>, ApiError> {
    check_pending_status_request(None, ids).await
}

pub(crate) async fn check_pending_status_request(
    headers: Option<&http::HeaderMap>,
    ids: Vec<i64>,
) -> Result<Vec<PendingStatusItem>, ApiError> {
    // 空列表或超过 100 条直接返回空，防止超大 IN 列表或滥用枚举。
    if ids.is_empty() || ids.len() > 100 {
        return Ok(vec![]);
    }

    // 公开轮询接口：挂 strict 限流防止高速遍历枚举评论状态。
    if let Some(headers) = headers {
        let ip = crate::api::rate_limit::get_client_ip(headers).await;
        if crate::api::rate_limit::check_strict_limit(&ip).is_err() {
            return Err(ApiError::BadRequest("请求过于频繁，请稍后再试".into()));
        }
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;
    let rows = client
        .query(
            "SELECT id, status FROM comments WHERE id = ANY($1)",
            &[&ids],
        )
        .await
        .map_err(AppError::query)?;

    let found: std::collections::HashMap<i64, String> = rows
        .iter()
        .map(|r| (r.get::<_, i64>(0), r.get::<_, String>(1)))
        .collect();

    Ok(ids
        .into_iter()
        .map(|id| PendingStatusItem {
            status: found
                .get(&id)
                .cloned()
                .unwrap_or_else(|| "gone".to_string()),
            id,
        })
        .collect())
}
