//! 文章写操作接口：创建、更新、软删除。
//!
//! 均需要 admin 权限，经 [`super::service`] 统一校验、渲染、落库并同步缓存失效。
//! Leptos server function，注册在 `/api` 路径下。

#![allow(clippy::too_many_arguments)]

use crate::api::error::ApiError;

use super::types::CreatePostResponse;
#[cfg(feature = "server")]
use super::{service, types::write_response};

admin_endpoint! {
    CreatePost, "create_post", create_post_request(headers);
    /// 创建一篇新文章。
    ///
    /// 校验标题与内容非空、slug 格式合法；未提供 slug 时从标题自动生成。
    /// 首次发布时填充 published_at，并同步标签与缓存失效。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_post(
        title: String,
        slug: Option<String>,
        summary: Option<String>,
        content_md: String,
        status: String,
        tags: Vec<String>,
        cover_image: Option<String>,
    ) -> Result<CreatePostResponse, ApiError> {
        let user = crate::api::auth::admin_user_request(headers).await?;
        let draft = service::PostDraft {
            title,
            slug,
            summary,
            content_md,
            status,
            tags,
            cover_image,
        };
        write_response(service::create(user.id, draft, None).await, "创建成功")
    }
}

admin_endpoint! {
    UpdatePost, "update_post", update_post_request(headers);
    /// 更新指定文章。
    ///
    /// 校验文章存在且属于当前 admin；处理 slug 变更、发布状态转换、标签同步，
    /// 并失效文章详情、列表、标签与统计缓存。传入 `expected_updated_at` 时启用乐观锁校验，
    /// 拒绝过期表单覆盖并发修改；缺省为 `None` 以兼容旧版客户端。
    #[allow(clippy::too_many_arguments)]
    pub async fn update_post(
        post_id: i32,
        title: String,
        slug: Option<String>,
        summary: Option<String>,
        content_md: String,
        status: String,
        tags: Vec<String>,
        cover_image: Option<String>,
        expected_updated_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<CreatePostResponse, ApiError> {
        let user = crate::api::auth::admin_user_request(headers).await?;
        let draft = service::PostDraft {
            title,
            slug,
            summary,
            content_md,
            status,
            tags,
            cover_image,
        };
        write_response(
            service::update(
                user.id,
                post_id,
                service::UpdatePost::Replace {
                    draft,
                    expected_updated_at,
                },
            )
            .await,
            "更新成功",
        )
    }
}

admin_endpoint! {
    DeletePost, "delete_post", delete_post_request(headers);
    /// 删除指定文章（软删除：设置 deleted_at）。
    ///
    /// 仅 admin 可调用；成功后按影响范围失效文章列表、标签云、统计、slug 及相关标签文章缓存。
    pub async fn delete_post(post_id: i32) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        write_response(
            service::act(post_id, None, service::PostAction::Trash).await,
            "删除成功",
        )
    }
}
