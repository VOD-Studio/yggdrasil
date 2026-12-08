//! 批量重建文章 HTML 与目录。
//!
//! 用于数据迁移或修复：遍历符合条件的文章，将 Markdown 重新渲染为 HTML，
//! 并更新 content_html 与 toc_html 字段。
//! Leptos server function，注册在 `/api` 路径下。
//! 仅在 `feature = "server"` 启用的服务端构建中执行数据库更新。

use crate::api::error::ApiError;

#[cfg(feature = "server")]
use super::helpers::render_post_fields_minimal;
#[cfg(feature = "server")]
use crate::api::error::AppError;
use crate::api::posts::{CreatePostResponse, RebuildResult};
#[cfg(feature = "server")]
use crate::db::pool::get_conn;

/// 单次重建批处理数量。每批 100 篇，保证单次调用在 30 s 请求超时内完成。
#[cfg(feature = "server")]
const REBUILD_BATCH_LIMIT: i64 = 100;
/// 返回给前端展示的最大错误条数。
#[cfg(feature = "server")]
const MAX_DISPLAY_ERRORS: usize = 5;

admin_endpoint! {
    RebuildContentHtml, "rebuild_content_html", rebuild_content_html_request(headers);
    /// 批量重建文章 content_html 与 toc_html（单批，客户端按游标续传）。
    ///
    /// 当 `rebuild_all` 为 true 时重建所有未删除文章；否则仅重建 content_html 为空的文章。
    /// 只处理 `id > after_id` 的前 [`REBUILD_BATCH_LIMIT`] 篇；批满时 `next_after_id` 给出续传游标，
    /// 为 None 表示已处理完。渲染在事务外进行，写回用 `updated_at` 乐观校验：渲染期间被编辑的文章
    /// 其写路径已自行渲染，这里跳过。渲染异常或写入失败会被捕获并汇总。
    pub async fn rebuild_content_html(
        rebuild_all: bool,
        after_id: i32,
    ) -> Result<RebuildResult, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        let client = get_conn().await.map_err(AppError::db_conn)?;

        // 两种模式都必须按游标分页：渲染失败的行 content_html 仍为 NULL，无游标会被反复选中。
        let missing_only = if rebuild_all {
            ""
        } else {
            "AND content_html IS NULL"
        };
        let query = format!(
            "SELECT id, content_md, updated_at FROM posts \
             WHERE deleted_at IS NULL {missing_only} AND id > $1 ORDER BY id LIMIT {REBUILD_BATCH_LIMIT}"
        );

        let mut rebuilt: u64 = 0;
        let mut failed: u64 = 0;
        let mut errors: Vec<String> = Vec::new();
        let mut aborted = false;

        let rows = client
            .query(&query, &[&after_id])
            .await
            .map_err(AppError::query)?;

        for row in &rows {
            let id: i32 = row.get(0);
            let content_md: String = row.get(1);
            let updated_at: chrono::DateTime<chrono::Utc> = row.get(2);

            // Markdown 渲染 + 度量派生收敛到 helper（R4）。
            let (content_html, toc_html, word_count, reading_time) =
                match render_post_fields_minimal(&content_md).await {
                    Ok(f) => f,
                    Err(_) => {
                        failed += 1;
                        if errors.len() < MAX_DISPLAY_ERRORS {
                            errors.push(format!("文章 #{id}: 渲染异常"));
                        }
                        continue;
                    }
                };

            match client
                .execute(
                    "UPDATE posts SET content_html = $1, toc_html = $2, word_count = $3, reading_time = $4 \
                     WHERE id = $5 AND updated_at = $6 AND deleted_at IS NULL",
                    &[
                        &content_html,
                        &toc_html,
                        &word_count,
                        &reading_time,
                        &id,
                        &updated_at,
                    ],
                )
                .await
            {
                Ok(1) => rebuilt += 1,
                // 渲染期间文章被编辑或删除：其写路径已自行渲染，跳过不计数。
                Ok(_) => {}
                Err(e) => {
                    failed += 1;
                    if errors.len() < MAX_DISPLAY_ERRORS {
                        errors.push(format!("文章 #{id}: DB 写入失败，已中止"));
                    }
                    tracing::error!("rebuild UPDATE 失败，中止本批: {:?}", e);
                    aborted = true;
                    break;
                }
            }
        }

        let next_after_id = if !aborted && rows.len() as i64 == REBUILD_BATCH_LIMIT {
            rows.last().map(|r| r.get::<_, i32>(0))
        } else {
            None
        };

        if rebuilt > 0 {
            crate::tasks::cache_sync::sync_after_write(&client).await;
        }

        Ok(RebuildResult {
            rebuilt,
            failed,
            errors,
            next_after_id,
        })
    }
}

admin_endpoint! {
    RebuildPostContentHtml, "rebuild_post_content_html", rebuild_post_content_html_request(headers);
    /// 重新渲染指定文章的 content_html 与 toc_html。
    ///
    /// 从数据库读取 content_md（`FOR UPDATE` 锁行，避免并发编辑产生非可重复读），
    /// 在阻塞线程池渲染 HTML，并更新 content_html / toc_html / word_count / reading_time。
    /// 仅 admin 可调用；成功后按影响范围失效文章列表、slug 单篇与搜索缓存。
    pub async fn rebuild_post_content_html(post_id: i32) -> Result<CreatePostResponse, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;

        let mut client = get_conn().await.map_err(AppError::db_conn)?;
        let tx = client.transaction().await.map_err(AppError::tx)?;

        // 在事务内锁行并读取 content_md / slug，避免并发更新导致用旧内容覆盖新内容
        // 或缓存失效目标过期（与 delete_post 一致的事务策略）。
        let row = tx
            .query_opt(
                "SELECT content_md, slug FROM posts WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
                &[&post_id],
            )
            .await
            .map_err(AppError::query)?;

        let Some(row) = row else {
            return Ok(CreatePostResponse::err("文章不存在".to_string()));
        };

        let content_md: String = row.get(0);
        let slug: String = row.get(1);

        // Markdown 渲染 + 度量派生收敛到 helper（R4）。
        let (content_html, toc_html, word_count, reading_time) =
            render_post_fields_minimal(&content_md).await?;

        tx.execute(
            "UPDATE posts SET content_html = $1, toc_html = $2, word_count = $3, reading_time = $4 WHERE id = $5",
            &[
                &content_html,
                &toc_html,
                &word_count,
                &reading_time,
                &post_id,
            ],
        )
        .await
        .map_err(AppError::query)?;

        tx.commit().await.map_err(AppError::tx)?;

        crate::tasks::cache_sync::sync_after_write(&client).await;

        Ok(CreatePostResponse::ok(
            "重建成功".to_string(),
            post_id,
            slug,
        ))
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::api::posts::{get_posts_by_tag, get_public_post_by_slug};
    use crate::request_ctx::scope_with_request;

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
    fn rebuild_pages_by_cursor_and_preserves_a_concurrent_edit() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db(
                "ygg_mcp_test",
                "TRUNCATE users, tags RESTART IDENTITY CASCADE;
                 INSERT INTO users (id, username, email, password_hash, role)
                 VALUES (1, 'rebuild_admin', 'rebuild@example.com', 'unused', 'admin');
                 INSERT INTO posts (id, author_id, title, slug, content_md, content_html, status, deleted_at)
                 SELECT n, 1, '文章 ' || n, 'rebuild-' || n,
                        '## 小节' || chr(10) || chr(10) || '当前正文', '<p>过期正文</p>', 'published',
                        CASE WHEN n = 103 THEN NOW() END
                 FROM generate_series(1, 103) AS n;
                 INSERT INTO tags (name) VALUES ('重建回归');
                 INSERT INTO post_tags (post_id, tag_id)
                 SELECT 100, id FROM tags WHERE name = '重建回归'",
            )
            .await;
            let token = crate::auth::session::generate_token();
            let token_hash = crate::auth::session::hash_token(&token);
            client
                .execute(
                    "INSERT INTO sessions (user_id, token_hash, expires_at)
                     VALUES (1, $1, NOW() + INTERVAL '1 hour')",
                    &[&token_hash],
                )
                .await
                .unwrap();
            let request = || {
                http::Request::builder()
                    .header("cookie", format!("session={token}"))
                    .body(())
                    .unwrap()
                    .into_parts()
                    .0
            };
            crate::cache::invalidate_all_post_caches();
            let public_post = || async {
                get_public_post_by_slug("rebuild-100".into())
                    .await.unwrap().post.unwrap()
            };
            let tagged = || async { get_posts_by_tag("重建回归".into()).await.unwrap() };
            assert_eq!(public_post().await.content_html.as_deref(), Some("<p>过期正文</p>"));
            assert_eq!(tagged().await.posts[0].word_count, 0);

            let mut editor = get_conn().await.unwrap();
            let edit = editor.transaction().await.unwrap();
            let blocker: i32 = edit
                .query_one("SELECT pg_backend_pid() FROM posts WHERE id = 1 FOR UPDATE", &[])
                .await.unwrap().get(0);
            let rebuild = tokio::spawn(scope_with_request(request(), rebuild_content_html(true, 0)));
            crate::db::wait_for_db_lock(&client, blocker).await;
            edit.execute(
                "UPDATE posts SET content_md = '新正文', content_html = '<p>新正文</p>',
                                  updated_at = NOW() + INTERVAL '1 second' WHERE id = 1",
                &[],
            ).await.unwrap();
            edit.commit().await.unwrap();

            let first = rebuild.await.unwrap().unwrap();
            assert_eq!((first.rebuilt, first.failed, first.next_after_id), (99, 0, Some(100)));
            let refreshed = public_post().await;
            assert!(refreshed.content_html.as_deref().unwrap().contains("当前正文"));
            assert!(refreshed.toc_html.as_deref().unwrap().contains("小节"));
            assert!(tagged().await.posts[0].word_count > 0);
            let second = scope_with_request(request(), rebuild_content_html(true, 100))
                .await.unwrap();
            assert_eq!((second.rebuilt, second.failed, second.next_after_id), (2, 0, None));

            let retained: Vec<String> = client
                .query("SELECT content_html FROM posts WHERE id IN (1, 103) ORDER BY id", &[])
                .await.unwrap().iter().map(|row| row.get(0)).collect();
            assert_eq!(retained, ["<p>新正文</p>", "<p>过期正文</p>"]);
        });
    }
}
