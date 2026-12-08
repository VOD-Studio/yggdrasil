//! 素材分页列表接口。
//!
//! 按引用状态（全部/引用中/孤儿）筛选、按文件名/alt 搜索、按时间或大小排序。
//! 同时返回各筛选维度计数与可清理孤儿统计，供 tabs 与「清理孤儿」按钮展示。
//! Leptos server function，注册在 `/api` 路径下，仅 admin 可用。

use crate::api::error::ApiError;

use super::types::{AssetListResponse, AssetPickerResponse};
#[cfg(feature = "server")]
use super::types::{AssetPickerItem, ASSETS_PER_PAGE};
#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
use crate::models::asset::{AssetFilter, AssetSort};

/// 孤儿清理保护窗：上传不满 7 天的无引用素材不可一键清理
/// （保护尚未首次保存的草稿引用）。
#[cfg(feature = "server")]
pub(crate) const PURGE_GRACE_DAYS: i32 = 7;

admin_endpoint! {
    ListAssets, "list_assets", list_assets_request(headers);
    /// 获取素材分页列表。
    pub async fn list_assets(
        filter: AssetFilter,
        query: String,
        sort: AssetSort,
        page: i32,
    ) -> Result<AssetListResponse, ApiError> {
        crate::api::auth::admin_user_request(headers).await?;
        list_assets_impl(filter, query, sort, page).await
    }
}

admin_endpoint! {
    ListPickerAssets, "list_picker_assets", list_picker_assets_request(headers);
    /// 获取素材选择器使用的列表与分页总数。
    pub async fn list_picker_assets(query: String, page: i32) -> Result<AssetPickerResponse, ApiError> {
        crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        let (rows, total) = query_asset_page(
            &client,
            AssetFilter::All,
            &query,
            AssetSort::CreatedDesc,
            page,
            "a.path, a.filename, a.alt",
        )
        .await?;
        let assets = rows
            .iter()
            .map(|row| AssetPickerItem {
                path: row.get("path"),
                filename: row.get("filename"),
                alt: row.get("alt"),
            })
            .collect();
        Ok(AssetPickerResponse { assets, total })
    }
}

#[cfg(feature = "server")]
async fn query_asset_page(
    client: &tokio_postgres::Client,
    filter: AssetFilter,
    query: &str,
    sort: AssetSort,
    page: i32,
    columns: &str,
) -> Result<(Vec<tokio_postgres::Row>, i64), AppError> {
    let per_page = i64::from(ASSETS_PER_PAGE);
    let offset = (i64::from(page.max(1)) - 1) * per_page;
    let query = query.trim();

    // 筛选/搜索条件统一拼进 WHERE；参数按出现顺序编号。
    let mut conditions: Vec<String> = Vec::new();
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = Vec::new();
    match filter {
        AssetFilter::Used => {
            conditions.push(super::ASSET_REF_CLAUSE.to_string());
        }
        AssetFilter::Orphan => {
            conditions.push(format!("NOT {}", super::ASSET_REF_CLAUSE));
        }
        AssetFilter::All => {}
    }
    if !query.is_empty() {
        params.push(&query);
        conditions.push(format!(
            "(a.filename ILIKE '%' || ${} || '%' OR a.alt ILIKE '%' || ${} || '%')",
            params.len(),
            params.len()
        ));
    }
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let order_clause = match sort {
        AssetSort::CreatedDesc => "a.created_at DESC, a.id",
        AssetSort::SizeDesc => "a.size_bytes DESC, a.id",
    };

    params.push(&per_page);
    let limit_idx = params.len();
    params.push(&offset);
    let offset_idx = params.len();
    let rows = client
        .query(
            &format!(
                "SELECT {columns} FROM assets a {where_clause} \
                 ORDER BY {order_clause} LIMIT ${limit_idx} OFFSET ${offset_idx}"
            ),
            &params,
        )
        .await
        .map_err(AppError::query)?;

    let total = client
        .query_one(
            &format!("SELECT COUNT(*) FROM assets a {where_clause}"),
            &params[..params.len() - 2],
        )
        .await
        .map_err(AppError::query)?
        .get(0);
    Ok((rows, total))
}

/// 共享素材操作；调用方须先完成管理员鉴权。
#[cfg(feature = "server")]
pub(crate) async fn list_assets_impl(
    filter: AssetFilter,
    query: String,
    sort: AssetSort,
    page: i32,
) -> Result<AssetListResponse, ApiError> {
    use crate::models::asset::{Asset, AssetDto, AssetRef, AssetRefPostStatus};

    let client = get_conn().await.map_err(AppError::db_conn)?;
    let (rows, total) = query_asset_page(
        &client,
        filter,
        &query,
        sort,
        page,
        "a.id, a.path, a.filename, a.mime, a.size_bytes, a.width, a.height, a.alt, a.created_at",
    )
    .await?;

    // 汇总计数：tabs 与「清理孤儿」按钮徽标。不受筛选/搜索影响，始终全局。
    // 孤儿 = 不存在任何文章、评论或头像引用（与 AssetFilter::Orphan 同语义）。
    // MATERIALIZED 阻止规划器把 used 展开回各 FILTER，确保每个素材只判定一次。
    let summary = client
        .query_one(
            &format!(
                "WITH s AS MATERIALIZED ( \
                    SELECT a.size_bytes, \
                           a.created_at < NOW() - make_interval(days => $1) AS purge_due, \
                           {asset_ref} AS used \
                    FROM assets a) \
                 SELECT \
                    COUNT(*) FILTER (WHERE used), \
                    COUNT(*) FILTER (WHERE NOT used), \
                    COUNT(*) FILTER (WHERE NOT used AND purge_due), \
                    COALESCE(SUM(size_bytes) FILTER (WHERE NOT used AND purge_due), 0)::bigint \
                 FROM s",
                asset_ref = super::ASSET_REF_CLAUSE
            ),
            &[&PURGE_GRACE_DAYS],
        )
        .await
        .map_err(AppError::query)?;

    // 分页后查询引用明细，按笔记、文章、评论、用户头像、友链头像的顺序插入。
    let ids: Vec<uuid::Uuid> = rows.iter().map(|r| r.get::<_, uuid::Uuid>("id")).collect();
    let mut refs_map: std::collections::HashMap<String, Vec<AssetRef>> =
        std::collections::HashMap::new();
    if !ids.is_empty() {
        let note_rows = client.query(
            "SELECT DISTINCT r.asset_id, n.id, CASE WHEN v.title='' THEN left(v.summary,48) ELSE v.title END AS title FROM note_asset_refs r JOIN notes n ON n.id=r.note_id JOIN note_revisions v ON v.note_id=n.id AND v.version=n.version WHERE r.asset_id=ANY($1) ORDER BY n.id",
            &[&ids],
        ).await.map_err(AppError::query)?;
        for row in note_rows {
            refs_map
                .entry(row.get::<_, uuid::Uuid>("asset_id").to_string())
                .or_default()
                .push(AssetRef::Note {
                    note_id: row.get("id"),
                    title: row.get("title"),
                });
        }
        // 1. 文章（asset_refs 表，含草稿与回收站——slug/status/deleted_at 供前端
        //    决定链接走向：已发布→前台新标签，其余→后台编辑页）。
        let ref_rows = client
            .query(
                "SELECT r.asset_id AS asset_id, p.id AS post_id, p.title, p.slug, \
                        p.status, p.deleted_at \
                 FROM asset_refs r JOIN posts p ON p.id = r.post_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY p.id",
                &[&ids],
            )
            .await
            .map_err(AppError::query)?;
        for rr in ref_rows {
            let asset_key: String = rr.get::<_, uuid::Uuid>("asset_id").to_string();
            let status = AssetRefPostStatus::resolve(
                rr.get::<_, &str>("status"),
                rr.get::<_, Option<chrono::DateTime<chrono::Utc>>>("deleted_at"),
            );
            refs_map.entry(asset_key).or_default().push(AssetRef::Post {
                post_id: rr.get("post_id"),
                title: rr.get("title"),
                slug: rr.get("slug"),
                status,
            });
        }

        // 2. 评论（comment_asset_refs，含回收站评论；所属文章信息供链接与展示）。
        let comment_rows = client
            .query(
                "SELECT r.asset_id AS asset_id, c.id AS comment_id, c.author_name, \
                        p.id AS post_id, p.title AS post_title, p.slug AS post_slug, \
                        p.status AS post_status, p.deleted_at AS post_deleted_at \
                 FROM comment_asset_refs r \
                 JOIN comments c ON c.id = r.comment_id \
                 JOIN posts p ON p.id = c.post_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY c.id",
                &[&ids],
            )
            .await
            .map_err(AppError::query)?;
        for rr in comment_rows {
            let asset_key: String = rr.get::<_, uuid::Uuid>("asset_id").to_string();
            let post_status = AssetRefPostStatus::resolve(
                rr.get::<_, &str>("post_status"),
                rr.get::<_, Option<chrono::DateTime<chrono::Utc>>>("post_deleted_at"),
            );
            refs_map
                .entry(asset_key)
                .or_default()
                .push(AssetRef::Comment {
                    comment_id: rr.get("comment_id"),
                    author_name: rr.get("author_name"),
                    post_id: rr.get("post_id"),
                    post_title: rr.get("post_title"),
                    post_slug: rr.get("post_slug"),
                    post_status,
                });
        }

        // 3. 用户头像（label = display_name 回退 username）。
        let user_rows = client
            .query(
                "SELECT r.asset_id AS asset_id, u.id AS user_id, u.username, u.display_name \
                 FROM user_avatar_asset_refs r \
                 JOIN users u ON u.id = r.user_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY u.id",
                &[&ids],
            )
            .await
            .map_err(AppError::query)?;
        for rr in user_rows {
            let asset_key: String = rr.get::<_, uuid::Uuid>("asset_id").to_string();
            let username: String = rr.get("username");
            let display_name: Option<String> = rr.get("display_name");
            let label = display_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(username);
            refs_map
                .entry(asset_key)
                .or_default()
                .push(AssetRef::UserAvatar {
                    user_id: rr.get("user_id"),
                    label,
                });
        }

        // 4. 友链头像。
        let friend_rows = client
            .query(
                "SELECT r.asset_id AS asset_id, f.id AS friend_id, f.name \
                 FROM friend_avatar_asset_refs r \
                 JOIN friend_links f ON f.id = r.friend_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY f.id",
                &[&ids],
            )
            .await
            .map_err(AppError::query)?;
        for rr in friend_rows {
            let asset_key: String = rr.get::<_, uuid::Uuid>("asset_id").to_string();
            refs_map
                .entry(asset_key)
                .or_default()
                .push(AssetRef::FriendAvatar {
                    friend_id: rr.get("friend_id"),
                    name: rr.get("name"),
                });
        }
    }

    let assets = rows
        .into_iter()
        .map(|row| {
            let id: String = row.get::<_, uuid::Uuid>("id").to_string();
            let refs = refs_map.remove(&id).unwrap_or_default();
            let ref_count = refs.len() as i64;
            AssetDto {
                asset: Asset {
                    id,
                    path: row.get("path"),
                    filename: row.get("filename"),
                    mime: row.get("mime"),
                    size_bytes: row.get("size_bytes"),
                    width: row.get("width"),
                    height: row.get("height"),
                    alt: row.get("alt"),
                    created_at: row.get("created_at"),
                },
                ref_count,
                refs,
            }
        })
        .collect();

    Ok(AssetListResponse {
        assets,
        total,
        used_count: summary.get(0),
        orphan_count: summary.get(1),
        purgeable_count: summary.get(2),
        purgeable_bytes: summary.get(3),
    })
}
