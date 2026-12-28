//! 文章写操作接口：创建、更新、软删除。
//!
//! 均需要 admin 权限，经 [`super::service`] 统一校验、渲染、落库并同步缓存失效。

use crate::api::error::ApiError;

use super::types::CreatePostResponse;
use super::{service, types::write_response};

/// 更新文章的 JSON 载荷（平铺 [`service::PostDraft`] 字段，缺省版本号向后兼容旧表单）。
#[derive(Debug, serde::Deserialize)]
pub(crate) struct UpdatePostRequest {
    pub post_id: i32,
    #[serde(flatten)]
    pub draft: service::PostDraft,
    pub expected_updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 创建一篇新文章。
///
/// 校验标题与内容非空、slug 格式合法；未提供 slug 时从标题自动生成。
/// 首次发布时填充 published_at，并同步标签与缓存失效。
pub(crate) async fn create_post_request(
    headers: Option<&http::HeaderMap>,
    draft: service::PostDraft,
) -> Result<CreatePostResponse, ApiError> {
    let user = crate::api::auth::admin_user_request(headers).await?;
    write_response(service::create(user.id, draft, None).await, "创建成功")
}

/// 更新指定文章。
///
/// 校验文章存在且属于当前 admin；处理 slug 变更、发布状态转换、标签同步，
/// 并失效文章详情、列表、标签与统计缓存。传入 `expected_updated_at` 时启用乐观锁校验，
/// 拒绝过期表单覆盖并发修改；缺省为 `None` 以兼容旧版客户端。
pub(crate) async fn update_post_request(
    headers: Option<&http::HeaderMap>,
    req: UpdatePostRequest,
) -> Result<CreatePostResponse, ApiError> {
    let user = crate::api::auth::admin_user_request(headers).await?;
    write_response(
        service::update(
            user.id,
            req.post_id,
            service::UpdatePost::Replace {
                draft: req.draft,
                expected_updated_at: req.expected_updated_at,
            },
        )
        .await,
        "更新成功",
    )
}

/// 删除指定文章（软删除：设置 deleted_at）。
///
/// 仅 admin 可调用；成功后按影响范围失效文章列表、标签云、统计、slug 及相关标签文章缓存。
pub(crate) async fn delete_post_request(
    headers: Option<&http::HeaderMap>,
    post_id: i32,
) -> Result<CreatePostResponse, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;
    write_response(
        service::act(post_id, None, service::PostAction::Trash).await,
        "删除成功",
    )
}
