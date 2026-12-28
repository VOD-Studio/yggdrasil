use super::*;
use crate::mcp::{auth::McpPrincipal, server::YggMcpServer};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

fn web_context() -> http::request::Parts {
    http::Request::builder()
        .header("cookie", "session=post-write-regression")
        .body(())
        .unwrap()
        .into_parts()
        .0
}

fn parts(scope: Option<TokenScope>) -> http::request::Parts {
    let (mut parts, _) = http::Request::new(()).into_parts();
    if let Some(scope) = scope {
        parts.extensions.insert(McpPrincipal {
            user_id: 1,
            scope,
            token_id: "test".into(),
        });
    }
    parts
}

fn write_ext() -> Extension<http::request::Parts> {
    Extension(parts(Some(TokenScope::Write)))
}

macro_rules! call_mcp {
    ($method:ident, $params:expr, $ext:expr) => {
        YggMcpServer.$method(Parameters($params), $ext).await
    };
    ($method:ident, $params:expr) => {
        call_mcp!($method, $params, write_ext())
    };
}

fn pid(post_id: i32) -> PostIdParams {
    PostIdParams { post_id }
}

fn result_json(result: CallToolResult) -> Value {
    serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap()
}

async fn mcp_update(payload: Value) -> Result<CallToolResult, McpError> {
    let p: UpdatePostParams = serde_json::from_value(payload).unwrap();
    call_mcp!(update_post, p)
}

async fn mcp_ok(payload: Value) {
    mcp_update(payload).await.unwrap();
}

async fn mcp_err(payload: Value) {
    assert!(mcp_update(payload).await.is_err());
}

async fn web_update(
    post_id: i32,
    title: &str,
    slug: Option<&str>,
    content: &str,
    status: &str,
    tags: &[&str],
    cover: Option<String>,
) -> Result<crate::api::posts::CreatePostResponse, crate::api::error::ApiError> {
    web_update_versioned(post_id, title, slug, content, status, tags, cover, None).await
}

async fn web_update_versioned(
    post_id: i32,
    title: &str,
    slug: Option<&str>,
    content: &str,
    status: &str,
    tags: &[&str],
    cover: Option<String>,
    expected_updated_at: Option<DateTime<Utc>>,
) -> Result<crate::api::posts::CreatePostResponse, crate::api::error::ApiError> {
    crate::api::posts::update_post_request(
        Some(&web_context().headers),
        crate::api::posts::UpdatePostRequest {
            post_id,
            draft: crate::api::posts::service::PostDraft {
                title: title.into(),
                slug: slug.map(str::to_string),
                summary: None,
                content_md: content.into(),
                status: status.into(),
                tags: tags.iter().map(|t| (*t).to_string()).collect(),
                cover_image: cover,
            },
            expected_updated_at,
        },
    )
    .await
}

async fn web_draft(
    post_id: i32,
    title: &str,
    slug: Option<&str>,
    content: &str,
    tags: &[&str],
) -> Result<crate::api::posts::CreatePostResponse, crate::api::error::ApiError> {
    web_update(post_id, title, slug, content, "draft", tags, None).await
}

async fn query_post(client: &tokio_postgres::Client, cols: &str, id: i32) -> tokio_postgres::Row {
    let sql = format!("SELECT {cols} FROM posts WHERE id=$1");
    client.query_one(&sql, &[&id]).await.unwrap()
}

async fn asset_ref_count(client: &tokio_postgres::Client, post_id: i32) -> i64 {
    client
        .query_one(
            "SELECT COUNT(*) FROM asset_refs WHERE post_id=$1",
            &[&post_id],
        )
        .await
        .unwrap()
        .get(0)
}

async fn post_tags(client: &deadpool_postgres::Client, post_id: i32) -> Vec<String> {
    crate::api::posts::helpers::fetch_post_tags(client, post_id)
        .await
        .unwrap()
}

#[test]
#[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
fn post_write_service_database() {
    crate::db::TEST_DATABASE_RUNTIME.block_on(post_write_service_database_impl());
}

async fn post_write_service_database_impl() {
    // 清理上次中途失败可能残留的临时约束，再重建夹具用户。
    let (_guard, client) = crate::db::fresh_db(
        "ygg_mcp_test",
        "ALTER TABLE tags DROP CONSTRAINT IF EXISTS ygg_test_reject_tag;
         TRUNCATE users RESTART IDENTITY CASCADE;
         INSERT INTO users(id,username,email,password_hash,role) VALUES
         (1,'post-owner','owner@test.invalid','unused','admin'),
         (2,'post-other','other@test.invalid','unused','blocked');",
    )
    .await;
    let hash = crate::auth::session::hash_token("post-write-regression");
    client
        .execute(
            "INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,$1,NOW()+INTERVAL '1 hour')",
            &[&hash],
        )
        .await
        .unwrap();
    let asset_id = uuid::Uuid::new_v4();
    let asset_path = format!("2026/10/12/{asset_id}.webp");
    let cover = format!("/uploads/{asset_path}");
    client
        .execute(
            "INSERT INTO assets(id,path,filename,mime,size_bytes,width,height) VALUES($1,$2,'fixture.webp','image/webp',1,1,1)",
            &[&asset_id, &asset_path],
        )
        .await
        .unwrap();

    // Web 与 MCP 写入产出完全一致的规范化字段。
    let web = crate::api::posts::create_post_request(
        Some(&web_context().headers),
        crate::api::posts::service::PostDraft {
            title: "  共同标题  ".into(),
            slug: Some("web-shared".into()),
            summary: Some("  摘要  ".into()),
            content_md: "# 正文\n\n共同内容".into(),
            status: "draft".into(),
            tags: vec![" tag ".into(), "tag".into()],
            cover_image: Some(cover.clone()),
        },
    )
    .await
    .unwrap();
    assert!(web.success);
    let web_id = web.post_id.unwrap();
    let mcp = result_json(
        call_mcp!(
            create_post,
            CreatePostParams {
                title: "  共同标题  ".into(),
                slug: Some("mcp-shared".into()),
                summary: Some("  摘要  ".into()),
                content_md: "# 正文\n\n共同内容".into(),
                status: "draft".into(),
                tags: vec![" tag ".into(), "tag".into()],
                cover_image: Some(cover.clone()),
                published_at: None,
            }
        )
        .unwrap(),
    );
    let mcp_id = mcp["post_id"].as_i64().unwrap() as i32;
    let values = client
        .query(
            "SELECT title,summary,content_md,content_html,word_count,reading_time,cover_image FROM posts WHERE id=ANY($1) ORDER BY id",
            &[&vec![web_id, mcp_id]],
        )
        .await
        .unwrap();
    for name in [
        "title",
        "summary",
        "content_md",
        "content_html",
        "cover_image",
    ] {
        assert_eq!(
            values[0].get::<_, Option<String>>(name),
            values[1].get::<_, Option<String>>(name),
            "{name}"
        );
    }
    for name in ["word_count", "reading_time"] {
        assert_eq!(values[0].get::<_, i32>(name), values[1].get::<_, i32>(name));
    }
    assert_eq!(post_tags(&client, web_id).await, vec!["tag"]);

    // 空白更新在落库前即被双入口拒绝。
    for (title, content) in [(" ", "正文"), ("标题", " \n")] {
        assert!(
            !web_draft(web_id, title, Some("web-shared"), content, &[])
                .await
                .unwrap()
                .success
        );
        mcp_err(json!({"post_id": mcp_id, "title": title, "content_md": content})).await;
    }
    assert_eq!(
        query_post(&client, "title", web_id)
            .await
            .get::<_, String>(0),
        "共同标题"
    );

    // PATCH 省略字段保留正文/封面；显式空封面清除素材引用。
    mcp_ok(json!({"post_id": mcp_id, "title": "改标题"})).await;
    let row = query_post(&client, "content_md,cover_image", mcp_id).await;
    assert_eq!(row.get::<_, String>(0), "# 正文\n\n共同内容");
    assert_eq!(row.get::<_, Option<String>>(1), Some(cover.clone()));
    mcp_ok(json!({"post_id": mcp_id, "cover_image": ""})).await;
    assert_eq!(asset_ref_count(&client, mcp_id).await, 0);

    // 仅状态变更也须失效标签缓存；重复发布不改 published_at；显式日期同步 created_at。
    let (tag_gen, _) = crate::cache::get_posts_by_tag("tag").await;
    crate::cache::set_posts_by_tag(tag_gen, "tag", vec![], 0).await;
    call_mcp!(publish_post, pid(mcp_id)).unwrap();
    assert!(crate::cache::get_posts_by_tag("tag").await.1.is_none());
    let published: DateTime<Utc> = query_post(&client, "published_at", mcp_id).await.get(0);
    call_mcp!(publish_post, pid(mcp_id)).unwrap();
    assert_eq!(
        query_post(&client, "published_at", mcp_id)
            .await
            .get::<_, DateTime<Utc>>(0),
        published
    );
    mcp_ok(json!({"post_id": mcp_id, "published_at": "2020-01-02"})).await;
    assert!(query_post(&client, "published_at=created_at", mcp_id)
        .await
        .get::<_, bool>(0));

    // 只带 status 的 PATCH 不能改写 created_at；拼错的状态直接报错不悄悄下线。
    let published_before: DateTime<Utc> = client
        .query_one(
            "UPDATE posts SET created_at='2019-05-06T00:00:00Z' WHERE id=$1 RETURNING published_at",
            &[&mcp_id],
        )
        .await
        .unwrap()
        .get(0);
    mcp_ok(json!({"post_id": mcp_id, "status": "published", "title": "MCP 重新发布"})).await;
    let kept = query_post(
        &client,
        "created_at='2019-05-06T00:00:00Z'::timestamptz, published_at",
        mcp_id,
    )
    .await;
    assert!(kept.get::<_, bool>(0), "created_at 被改写");
    assert_eq!(kept.get::<_, DateTime<Utc>>(1), published_before);
    mcp_err(json!({"post_id": mcp_id, "status": "Published"})).await;
    assert_eq!(
        query_post(&client, "status", mcp_id)
            .await
            .get::<_, String>(0),
        "published"
    );

    // 省略封面更新正文保留封面；显式空日期/空标签可清空。
    mcp_ok(json!({"post_id": mcp_id, "cover_image": cover})).await;
    let created: DateTime<Utc> = query_post(&client, "created_at", mcp_id).await.get(0);
    mcp_ok(json!({"post_id": mcp_id, "published_at": "", "tags": [], "content_md": "替换正文"}))
        .await;
    let row = query_post(
        &client,
        "published_at,created_at,cover_image,summary",
        mcp_id,
    )
    .await;
    assert!(row.get::<_, Option<DateTime<Utc>>>(0).is_none());
    assert_eq!(row.get::<_, DateTime<Utc>>(1), created);
    assert_eq!(row.get::<_, Option<String>>(2), Some(cover.clone()));
    assert_eq!(row.get::<_, Option<String>>(3), Some("替换正文".into()));
    assert!(post_tags(&client, mcp_id).await.is_empty());

    // 超长标签在写库前被校验拒绝，不触及数据库。
    let long_tag = "x".repeat(300);
    let rejected = web_draft(
        web_id,
        "不应落库",
        Some("web-shared"),
        "新正文",
        &[&long_tag],
    )
    .await
    .unwrap();
    assert!(!rejected.success);
    assert_eq!(rejected.message, "单个标签过长（上限 50 字符）");

    // 临时约束使标签写入在文章 UPDATE 之后失败，验证整笔事务回滚。
    client
        .batch_execute(
            "ALTER TABLE tags DROP CONSTRAINT IF EXISTS ygg_test_reject_tag;
             ALTER TABLE tags ADD CONSTRAINT ygg_test_reject_tag CHECK (name <> 'reject-me') NOT VALID;",
        )
        .await
        .unwrap();
    let failure = web_draft(
        web_id,
        "不应落库",
        Some("web-shared"),
        "新正文",
        &["reject-me"],
    )
    .await;
    client
        .batch_execute("ALTER TABLE tags DROP CONSTRAINT ygg_test_reject_tag;")
        .await
        .unwrap();
    assert!(failure.is_err());
    let row = query_post(&client, "title,content_md,cover_image", web_id).await;
    assert_eq!(row.get::<_, String>(0), "共同标题");
    assert_eq!(row.get::<_, String>(1), "# 正文\n\n共同内容");
    assert_eq!(row.get::<_, Option<String>>(2), Some(cover.clone()));
    assert_eq!(post_tags(&client, web_id).await, vec!["tag"]);
    assert_eq!(asset_ref_count(&client, web_id).await, 1);

    // 完整替换重算 slug/summary、清空可空字段，并保留已发布文章的发布/创建时间。
    assert!(
        web_update(
            web_id,
            "共同标题",
            Some("web-shared"),
            "# 正文\n\n共同内容",
            "published",
            &["tag"],
            Some(cover),
        )
        .await
        .unwrap()
        .success
    );
    let before = query_post(&client, "published_at,created_at", web_id).await;
    assert!(crate::api::posts::load_public_post("web-shared")
        .await
        .unwrap()
        .is_some());
    assert!(crate::cache::get_post_by_slug("web-shared")
        .await
        .1
        .is_some());
    let (tag_gen, _) = crate::cache::get_posts_by_tag("tag").await;
    crate::cache::set_posts_by_tag(tag_gen, "tag", vec![], 0).await;
    let replaced = web_update(
        web_id,
        "新完整标题",
        None,
        "新的正文",
        "published",
        &[],
        None,
    )
    .await
    .unwrap();
    assert!(replaced.success);
    assert_eq!(replaced.slug.as_deref(), Some("xin-wan-zheng-biao-ti"));
    let after = query_post(
        &client,
        "summary,cover_image,published_at,created_at",
        web_id,
    )
    .await;
    assert_eq!(after.get::<_, Option<String>>(0), Some("新的正文".into()));
    assert!(after.get::<_, Option<String>>(1).is_none());
    assert_eq!(
        after.get::<_, Option<DateTime<Utc>>>(2),
        before.get::<_, Option<DateTime<Utc>>>(0)
    );
    assert_eq!(
        after.get::<_, DateTime<Utc>>(3),
        before.get::<_, DateTime<Utc>>(1)
    );
    assert!(post_tags(&client, web_id).await.is_empty());
    assert_eq!(asset_ref_count(&client, web_id).await, 0);
    assert!(crate::cache::get_post_by_slug("web-shared")
        .await
        .1
        .is_none());
    assert!(crate::cache::get_posts_by_tag("tag").await.1.is_none());

    // 越权编辑与回收站文章编辑均被拒绝。
    let foreign = service::create(
        2,
        PostDraft {
            title: "其他作者".into(),
            slug: Some("foreign".into()),
            summary: None,
            content_md: "正文".into(),
            status: "draft".into(),
            tags: vec![],
            cover_image: None,
        },
        None,
    )
    .await
    .unwrap();
    assert!(service::update(
        1,
        foreign.post_id,
        UpdatePost::Patch(PostPatch {
            title: Some("越权".into()),
            ..Default::default()
        })
    )
    .await
    .is_err());
    assert!(
        !web_draft(foreign.post_id, "越权", None, "正文", &[])
            .await
            .unwrap()
            .success
    );
    mcp_err(json!({"post_id": foreign.post_id, "title": "越权"})).await;
    call_mcp!(trash_post, pid(mcp_id)).unwrap();
    mcp_err(json!({"post_id": mcp_id, "title": "回收站不能编辑"})).await;
    client
        .execute("DELETE FROM assets WHERE id=$1", &[&asset_id])
        .await
        .unwrap();
}

/// Run only against a disposable database named ygg_mcp_test.
#[test]
#[ignore = "requires disposable DATABASE_URL database ygg_mcp_test"]
fn private_post_workflow_database() {
    crate::db::TEST_DATABASE_RUNTIME.block_on(private_post_workflow_database_impl());
}

async fn private_post_workflow_database_impl() {
    let (_guard, client) = crate::db::fresh_db(
        "ygg_mcp_test",
        "TRUNCATE users CASCADE;
         INSERT INTO users (id, username, email, password_hash, role) VALUES
             (1, 'mcp-owner', 'owner@test.invalid', 'unused', 'admin'),
             (2, 'mcp-other', 'other@test.invalid', 'unused', 'blocked');
         INSERT INTO posts (id, author_id, title, slug, content_md, content_html, status) VALUES
             (101, 1, 'Draft 100%_', 'mcp-draft', 'draft body', '<p>draft body</p>', 'draft'),
             (102, 2, 'Other draft', 'mcp-other', 'private', '<p>private</p>', 'draft'),
             (103, 1, 'Published', 'mcp-published', 'public', '<p>public</p>', 'published');",
    )
    .await;

    let filter = ListPostsParams {
        status: Some("draft".into()),
        query: Some("100%_".into()),
        ..Default::default()
    };
    let list = result_json(call_mcp!(list_posts, filter).unwrap());
    assert_eq!(list["total"], 1);
    assert_eq!(list["posts"][0]["id"], 101);

    let post = result_json(call_mcp!(get_post_by_id, pid(101)).unwrap());
    assert_eq!(post["content_md"], "draft body");
    assert!(post["updated_at"].is_string());
    assert!(call_mcp!(get_post_by_id, pid(102)).is_err());
    assert!(crate::mcp::tools::read::get_published_by_slug("mcp-draft")
        .await
        .unwrap()
        .is_none());

    client
        .batch_execute(
            "UPDATE posts SET deleted_at = NOW() WHERE id IN (101, 102);
             INSERT INTO posts (id, author_id, title, slug, content_md, status) VALUES
             (104, 1, 'Slug collision', 'mcp-draft', 'body', 'draft');",
        )
        .await
        .unwrap();
    let trash = result_json(call_mcp!(list_trashed_posts, ListPostsParams::default()).unwrap());
    assert_eq!(trash["total"], 1);
    assert_eq!(trash["posts"][0]["id"], 101);
    assert!(trash["posts"][0]["deleted_at"].is_string());

    let denied = result_json(call_mcp!(restore_post, pid(102)).unwrap());
    assert_eq!(denied["success"], false);
    let restored = result_json(call_mcp!(restore_post, pid(101)).unwrap());
    assert_eq!(restored["success"], true);
    assert_ne!(restored["slug"], "mcp-draft");

    let row = query_post(&client, "status, deleted_at", 101).await;
    assert_eq!(row.get::<_, String>(0), "draft");
    assert!(row.get::<_, Option<DateTime<Utc>>>(1).is_none());

    let before: DateTime<Utc> = query_post(&client, "updated_at", 101).await.get(0);
    let versioned = |title: &str, version: DateTime<Utc>| json!({"post_id": 101, "title": title, "expected_updated_at": version.to_rfc3339()});
    // 携带同一版本并发写入时只能有一个成功。
    let (a, b) = tokio::join!(
        mcp_update(versioned("writer-a", before)),
        mcp_update(versioned("writer-b", before)),
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let (winner, conflict) = match (a, b) {
        (Ok(winner), Err(conflict)) | (Err(conflict), Ok(winner)) => (winner, conflict),
        _ => panic!("exactly one concurrent writer must succeed"),
    };
    assert!(conflict.message.contains("conflict"));
    let winner = result_json(winner);
    let after = query_post(&client, "title, updated_at", 101).await;
    assert_eq!(
        winner["updated_at"],
        serde_json::to_value(after.get::<_, DateTime<Utc>>(1)).unwrap()
    );
    mcp_err(versioned("stale overwrite", before)).await;
    assert_eq!(
        query_post(&client, "title", 101).await.get::<_, String>(0),
        after.get::<_, String>(0)
    );

    // Web/后端直接修改同样令旧版本号失效；不带版本号的旧调用保持兼容。
    let version = after.get::<_, DateTime<Utc>>(1);
    client
        .execute(
            "UPDATE posts SET title = 'web edit', updated_at = clock_timestamp() WHERE id = 101",
            &[],
        )
        .await
        .unwrap();
    mcp_err(versioned("stale web overwrite", version)).await;
    mcp_ok(json!({"post_id": 101, "title": "legacy update"})).await;

    // Web 全量更新携带版本号时同样拒绝过期表单覆盖，并在成功后返回新 updated_at。
    let hash = crate::auth::session::hash_token("post-write-regression");
    client
        .execute(
            "INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,$1,NOW()+INTERVAL '1 hour')",
            &[&hash],
        )
        .await
        .unwrap();
    let v0: DateTime<Utc> = query_post(&client, "updated_at", 101).await.get(0);
    let ok_a = web_update_versioned(
        101,
        "更新 A",
        Some("restore-collision-2"),
        "正文 A",
        "draft",
        &[],
        None,
        Some(v0),
    )
    .await
    .unwrap();
    assert!(ok_a.success);
    let v1 = ok_a.updated_at.expect("web update must return updated_at");
    assert!(v1 > v0);

    let stale_b = web_update_versioned(
        101,
        "更新 B",
        Some("restore-collision-2"),
        "正文 B",
        "draft",
        &[],
        None,
        Some(v0),
    )
    .await
    .unwrap();
    assert!(!stale_b.success);
    assert!(stale_b.message.contains("已被修改"));
    assert_eq!(
        query_post(&client, "title", 101).await.get::<_, String>(0),
        "更新 A"
    );

    // 拿到最新 updated_at 后同一页面可以继续保存。
    let ok_next = web_update_versioned(
        101,
        "更新 C",
        Some("restore-collision-2"),
        "正文 C",
        "draft",
        &[],
        None,
        Some(v1),
    )
    .await
    .unwrap();
    assert!(ok_next.success);
    assert!(ok_next.updated_at.unwrap() > v1);

    // 并发创建相同基础 slug 时，唯一冲突应通过 savepoint 自动顺延后缀并全部成功。
    let make_draft = |idx: usize| PostDraft {
        title: format!("并发文章 {idx}"),
        slug: Some("concurrent-slug".into()),
        summary: None,
        content_md: format!("并发正文 {idx}"),
        status: "draft".into(),
        tags: vec![],
        cover_image: None,
    };
    let (r1, r2, r3, r4) = tokio::join!(
        service::create(1, make_draft(1), None),
        service::create(1, make_draft(2), None),
        service::create(1, make_draft(3), None),
        service::create(1, make_draft(4), None),
    );
    let mut slugs = vec![
        r1.unwrap().slug,
        r2.unwrap().slug,
        r3.unwrap().slug,
        r4.unwrap().slug,
    ];
    slugs.sort();
    assert_eq!(
        slugs,
        vec![
            "concurrent-slug",
            "concurrent-slug-2",
            "concurrent-slug-3",
            "concurrent-slug-4",
        ]
    );

    // 未提交的竞争 slug 对查询不可见，改名和恢复要在唯一索引冲突后重新选名。
    for (base, restore) in [("rename-race", false), ("restore-race", true)] {
        if restore {
            client
                .execute(
                    "UPDATE posts SET slug = $1, deleted_at = NOW() WHERE id = 101",
                    &[&base],
                )
                .await
                .unwrap();
        }
        let mut connection = get_conn().await.unwrap();
        let competitor = connection.transaction().await.unwrap();
        let blocker: i32 = competitor
            .query_one(
                "INSERT INTO posts (author_id, title, slug, content_md, status)
                 VALUES (1, '竞争文章', $1, '正文', 'draft') RETURNING pg_backend_pid()",
                &[&base],
            )
            .await
            .unwrap()
            .get(0);
        let writer = tokio::spawn(async move {
            if restore {
                let result = result_json(call_mcp!(restore_post, pid(101)).unwrap());
                assert_eq!(result["success"], true);
                result["slug"].as_str().unwrap().to_owned()
            } else {
                service::update(
                    1,
                    101,
                    UpdatePost::Patch(PostPatch {
                        slug: Some(base.to_owned()),
                        ..Default::default()
                    }),
                )
                .await
                .unwrap()
                .slug
            }
        });
        crate::db::wait_for_db_lock(&client, blocker).await;
        competitor.commit().await.unwrap();
        let expected = format!("{base}-2");
        assert_eq!(writer.await.unwrap(), expected);
        let row = query_post(&client, "slug, deleted_at", 101).await;
        assert_eq!(row.get::<_, String>(0), expected);
        assert!(row.get::<_, Option<DateTime<Utc>>>(1).is_none());
    }
}

#[test]
fn expected_version_requires_precise_timestamp() {
    assert!(parse_expected_updated_at(None).unwrap().is_none());
    for bad in ["2026-09-16", "invalid"] {
        assert!(parse_expected_updated_at(Some(bad)).is_err());
    }
    assert_eq!(
        parse_expected_updated_at(Some("2026-09-16T08:00:00.123456+08:00")).unwrap(),
        parse_expected_updated_at(Some("2026-09-16T00:00:00.123456Z")).unwrap()
    );
}

#[test]
fn list_validates_status_bounds_paging_and_escapes_search() {
    let mut p = ListPostsParams::default();
    assert_eq!(p.normalize().unwrap(), (1, 20, "%".repeat(2)));
    p.page = Some(i32::MIN);
    p.per_page = Some(i32::MAX);
    p.query = Some("  100%_  ".into());
    assert_eq!(p.normalize().unwrap(), (1, 50, r"%100\%\_%".into()));
    p.status = Some("unknown".into());
    assert!(p.normalize().is_err());
}

#[tokio::test]
async fn private_reads_reject_missing_and_read_only_principals_before_io() {
    for scope in [None, Some(TokenScope::Read)] {
        let ext = || Extension(parts(scope));
        assert!(call_mcp!(list_trashed_posts, ListPostsParams::default(), ext()).is_err());
        assert!(call_mcp!(restore_post, pid(101), ext()).is_err());
        assert!(call_mcp!(list_posts, ListPostsParams::default(), ext()).is_err());
        assert!(call_mcp!(get_post_by_id, pid(1), ext()).is_err());
    }
}
