//! 评论模块：提供评论的 CRUD、Markdown 渲染、审核状态流转与分页查询。
//!
//! `/api` 下的公开提交和读取接口由 Axum 处理，后台接口迁移期间保留旧注册方式。
//! 仅在 `feature = "server"` 启用的服务端构建中执行数据库操作与缓存失效。

#![allow(clippy::unused_unit, deprecated, unused_imports)]

mod check;
mod create;
mod helpers;
mod list;
mod markdown;
mod read;
mod types;
mod update;

#[cfg(feature = "server")]
pub(crate) use list::get_all_comments_request;
#[cfg(feature = "server")]
pub(crate) use update::{
    approve_comment_request, batch_update_comment_status_request, restore_comments_request,
    spam_comment_request, trash_comment_request,
};

/// 查询一组评论的当前审核状态。
pub use check::check_pending_status;
#[cfg(feature = "server")]
pub(crate) use check::check_pending_status_request;
/// 创建一条新评论。
pub use create::create_comment;
#[cfg(feature = "server")]
pub(crate) use create::{create_comment_request, CreateComment};
/// 获取全部评论分页列表。
pub use list::get_all_comments;
/// 后台评论分页列表（不鉴权，供 web 与 MCP 入口共用）。
#[cfg(feature = "server")]
pub(crate) use list::{list_admin_comments_impl, load_admin_comments_page};
/// 获取指定文章的已审核评论列表。
pub use read::get_comments;
/// 评论 API 的请求与响应数据结构。
pub use types::*;
/// 通过指定评论。
pub use update::approve_comment;
/// 批量更新评论状态。
pub use update::batch_update_comment_status;
/// 从回收站恢复评论（回到待审）。
pub use update::restore_comments;
/// 将指定评论标记为垃圾评论。
pub use update::spam_comment;
/// 将指定评论移入回收站。
pub use update::trash_comment;
/// 评论审核通过/垃圾/回收站（不鉴权，供 web 与 MCP 入口共用）。
#[cfg(feature = "server")]
pub(crate) use update::{approve_comment_impl, spam_comment_impl, trash_comment_impl};

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn concurrent_comment_submissions_and_moderation_refresh_public_reads() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db(
                "ygg_mcp_test",
                "TRUNCATE users, posts, comments RESTART IDENTITY CASCADE;
                 INSERT INTO users (id, username, email, password_hash, role)
                 VALUES (1, 'comment_admin', 'owner@example.com', 'unused', 'admin');
                 INSERT INTO posts (id, author_id, title, slug, content_md, status)
                 VALUES (1, 1, '文章', 'comments-test', '正文', 'published'),
                        (2, 1, '另一篇', 'other-comments-test', '正文', 'published')",
            )
            .await;
            crate::cache::invalidate_all_comments();
            assert_eq!(get_comments(1).await.unwrap().count, 0);

            let submit = |content: &'static str| {
                create_comment(
                    1,
                    None,
                    "读者".into(),
                    "reader@example.com".into(),
                    Some("https://example.com/reader".into()),
                    content.into(),
                    String::new(),
                )
            };
            let submissions = futures::future::join_all(
                ["同一条评论", " 同一条评论 ", "同一条评论", "同一条评论"].map(submit),
            )
            .await;
            let mut ids = Vec::new();
            for result in submissions {
                let response = result.unwrap();
                if response.success {
                    ids.push(response.comment_id.unwrap());
                } else {
                    assert_eq!(response.error_code.as_deref(), Some("duplicate"));
                }
            }
            assert_eq!(ids.len(), 1);
            let id = ids[0];
            assert_eq!(
                client
                    .query_one("SELECT count(*) FROM comments", &[])
                    .await
                    .unwrap()
                    .get::<_, i64>(0),
                1
            );
            assert_eq!(
                check_pending_status(vec![id]).await.unwrap()[0].status,
                "pending"
            );
            assert_eq!(get_comments(1).await.unwrap().count, 0);

            assert!(approve_comment_impl(id).await.unwrap());
            assert_eq!(
                check_pending_status(vec![id]).await.unwrap()[0].status,
                "approved"
            );
            let approved = get_comments(1).await.unwrap();
            assert_eq!(approved.count, 1);
            assert_eq!(approved.comments[0].id, id);
            assert_eq!(approved.comments[0].author_name, "读者");
            assert_eq!(
                approved.comments[0].author_url.as_deref(),
                Some("https://example.com/reader")
            );
            assert_eq!(get_comments(2).await.unwrap().count, 0);

            assert!(trash_comment_impl(id).await.unwrap());
            assert_eq!(
                check_pending_status(vec![id]).await.unwrap()[0].status,
                "trash"
            );
            assert_eq!(get_comments(1).await.unwrap().count, 0);
        });
    }
}
