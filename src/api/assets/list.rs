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

    let assets = asset_details_for(&client, rows).await?;

    Ok(AssetListResponse {
        assets,
        total,
        used_count: summary.get(0),
        orphan_count: summary.get(1),
        purgeable_count: summary.get(2),
        purgeable_bytes: summary.get(3),
    })
}

#[cfg(feature = "server")]
fn asset_from_row(row: &tokio_postgres::Row) -> crate::models::asset::Asset {
    crate::models::asset::Asset {
        id: row.get::<_, uuid::Uuid>("id").to_string(),
        path: row.get("path"),
        filename: row.get("filename"),
        mime: row.get("mime"),
        size_bytes: row.get("size_bytes"),
        width: row.get("width"),
        height: row.get("height"),
        alt: row.get("alt"),
        created_at: row.get("created_at"),
    }
}

#[cfg(feature = "server")]
async fn asset_details_for(
    client: &tokio_postgres::Client,
    rows: Vec<tokio_postgres::Row>,
) -> Result<Vec<crate::models::asset::AssetDto>, AppError> {
    use crate::models::asset::{AssetDto, AssetRef, AssetRefPostStatus};

    // 分页后查询引用明细，按笔记、文章、评论、用户头像、友链头像的顺序插入。
    let ids: Vec<uuid::Uuid> = rows.iter().map(|r| r.get::<_, uuid::Uuid>("id")).collect();
    let mut refs_map: std::collections::HashMap<String, Vec<AssetRef>> =
        std::collections::HashMap::new();
    if !ids.is_empty() {
        let params: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[&ids];
        let (note_rows, ref_rows, comment_rows, user_rows, friend_rows) = tokio::try_join!(
            client.query("SELECT DISTINCT r.asset_id, n.id, CASE WHEN v.title='' THEN left(v.summary,48) ELSE v.title END AS title FROM note_asset_refs r JOIN notes n ON n.id=r.note_id JOIN note_revisions v ON v.note_id=n.id AND v.version=n.version WHERE r.asset_id=ANY($1) ORDER BY n.id",
            params),
            client.query("SELECT r.asset_id AS asset_id, p.id AS post_id, p.title, p.slug, \
                        p.status, p.deleted_at \
                 FROM asset_refs r JOIN posts p ON p.id = r.post_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY p.id",
                params),
            client.query("SELECT r.asset_id AS asset_id, c.id AS comment_id, c.author_name, \
                        p.id AS post_id, p.title AS post_title, p.slug AS post_slug, \
                        p.status AS post_status, p.deleted_at AS post_deleted_at \
                 FROM comment_asset_refs r \
                 JOIN comments c ON c.id = r.comment_id \
                 JOIN posts p ON p.id = c.post_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY c.id",
                params),
            client.query("SELECT r.asset_id AS asset_id, u.id AS user_id, u.username, u.display_name \
                 FROM user_avatar_asset_refs r \
                 JOIN users u ON u.id = r.user_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY u.id",
                params),
            client.query("SELECT r.asset_id AS asset_id, f.id AS friend_id, f.name \
                 FROM friend_avatar_asset_refs r \
                 JOIN friend_links f ON f.id = r.friend_id \
                 WHERE r.asset_id = ANY($1) \
                 ORDER BY f.id",
                params),
        )
        .map_err(AppError::query)?;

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
                asset: asset_from_row(&row),
                ref_count,
                refs,
            }
        })
        .collect();

    Ok(assets)
}

#[cfg(feature = "server")]
pub(crate) struct AssetCard {
    pub(crate) id: String,
    pub(crate) path: String,
    pub(crate) filename: String,
    pub(crate) size_bytes: i64,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) has_alt: bool,
    pub(crate) references: i64,
    pub(crate) reference_type: i32,
}

#[cfg(feature = "server")]
pub(crate) struct AssetCardPage {
    pub(crate) cards: Vec<AssetCard>,
    pub(crate) total: i64,
    pub(crate) used: i64,
    pub(crate) orphan: i64,
    pub(crate) purgeable: i64,
    pub(crate) purgeable_bytes: i64,
}

/// 素材网格只读取缩略图和引用概况。全局统计、筛选后的数量和本页素材来自同一次查询。
#[cfg(feature = "server")]
pub(crate) async fn list_asset_cards(
    filter: AssetFilter,
    query: &str,
    sort: AssetSort,
    page: i32,
) -> Result<AssetCardPage, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let per_page = i64::from(ASSETS_PER_PAGE);
    let offset = (i64::from(page.max(1)) - 1) * per_page;
    let selected_use = match filter {
        AssetFilter::All => None,
        AssetFilter::Used => Some(true),
        AssetFilter::Orphan => Some(false),
    };
    let order = match sort {
        AssetSort::CreatedDesc => "created_at DESC, id",
        AssetSort::SizeDesc => "size_bytes DESC, id",
    };
    let sql = format!(
        "WITH indexed AS MATERIALIZED (
            SELECT a.id, a.size_bytes, a.created_at, a.filename, a.alt,
                   a.created_at < NOW() - make_interval(days => $1) AS age,
                   {reference} AS used
            FROM assets a
         ), counts AS (
            SELECT COUNT(*) FILTER (WHERE used) AS used,
                   COUNT(*) FILTER (WHERE NOT used) AS orphan,
                   COUNT(*) FILTER (WHERE NOT used AND age) AS purgeable,
                   COALESCE(SUM(size_bytes) FILTER (WHERE NOT used AND age), 0)::bigint AS purgeable_bytes
            FROM indexed
         ), filtered AS MATERIALIZED (
            SELECT id, size_bytes, created_at FROM indexed
            WHERE ($2::bool IS NULL OR used = $2)
              AND ($3 = '' OR filename ILIKE '%' || $3 || '%' OR alt ILIKE '%' || $3 || '%')
         ), current AS (
            SELECT id, row_number() OVER (ORDER BY {order}) AS position FROM filtered
            ORDER BY {order} LIMIT $4 OFFSET $5
         )
         SELECT a.id, a.path, a.filename, a.size_bytes, a.width, a.height, a.alt,
                ref.ref_count, ref.first_type, counts.*,
                (SELECT COUNT(*) FROM filtered) AS total
         FROM counts LEFT JOIN current ON true LEFT JOIN assets a ON a.id = current.id
         LEFT JOIN LATERAL (
            SELECT SUM(n)::bigint AS ref_count, MIN(kind) FILTER (WHERE n > 0) AS first_type
            FROM (
                SELECT 1 AS kind, COUNT(DISTINCT note_id) AS n FROM note_asset_refs WHERE asset_id = a.id
                UNION ALL SELECT 2, COUNT(*) FROM asset_refs WHERE asset_id = a.id
                UNION ALL SELECT 3, COUNT(*) FROM comment_asset_refs WHERE asset_id = a.id
                UNION ALL SELECT 4, COUNT(*) FROM user_avatar_asset_refs WHERE asset_id = a.id
                UNION ALL SELECT 5, COUNT(*) FROM friend_avatar_asset_refs WHERE asset_id = a.id
            ) AS buckets
         ) AS ref ON a.id IS NOT NULL ORDER BY current.position",
        reference = super::ASSET_REF_CLAUSE,
    );
    let rows = client
        .query(
            &sql,
            &[
                &PURGE_GRACE_DAYS,
                &selected_use,
                &query.trim(),
                &per_page,
                &offset,
            ],
        )
        .await
        .map_err(AppError::query)?;
    let stats = &rows[0];
    let cards = rows
        .iter()
        .filter_map(|row| {
            Some(AssetCard {
                id: row.get::<_, Option<uuid::Uuid>>("id")?.to_string(),
                path: row.get("path"),
                filename: row.get("filename"),
                size_bytes: row.get("size_bytes"),
                width: row.get("width"),
                height: row.get("height"),
                has_alt: row
                    .get::<_, Option<&str>>("alt")
                    .is_some_and(|alt| !alt.trim().is_empty()),
                references: row.get("ref_count"),
                reference_type: row.get::<_, Option<i32>>("first_type").unwrap_or_default(),
            })
        })
        .collect();
    Ok(AssetCardPage {
        cards,
        total: stats.get("total"),
        used: stats.get("used"),
        orphan: stats.get("orphan"),
        purgeable: stats.get("purgeable"),
        purgeable_bytes: stats.get("purgeable_bytes"),
    })
}

#[cfg(feature = "server")]
pub(crate) async fn load_asset_detail(
    id: uuid::Uuid,
) -> Result<Option<crate::models::asset::AssetDto>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let rows = client
        .query(
            "SELECT id, path, filename, mime, size_bytes, width, height, alt, created_at FROM assets WHERE id=$1",
            &[&id],
        )
        .await
        .map_err(AppError::query)?;
    Ok(asset_details_for(&client, rows).await?.into_iter().next())
}
