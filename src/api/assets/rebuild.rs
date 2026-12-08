//! 素材索引全量重建接口。
//!
//! 以磁盘为准自愈 DB 与文件系统的不一致：
//! 1. 扫 `uploads/`（跳过 `.cache` 等点目录）→ upsert assets（技术字段变化才更新，保留 alt 与原始文件名）；
//! 2. 删除文件已消失的 DB 行（refs 级联）；
//! 3. 全表扫 posts（含回收站）、笔记快照、评论（含回收站）与头像，重建文章、笔记、评论、头像引用。
//!
//! 幂等：重跑结果相同（技术字段无变化时 updated 为 0，alt 与 filename 不被覆盖）。
//! 幂等性由「手动触发」语义承载，非常态路径。Leptos server function，仅 admin 可用。

use crate::api::error::ApiError;

use super::types::RebuildAssetsResponse;

/// 可登记的图片扩展名（与 upload.rs 的 ALLOWED_MIME_TYPES 对应）。
#[cfg(feature = "server")]
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp"];

#[cfg(feature = "server")]
/// 扫描到的磁盘文件信息（spawn_blocking 产物）。
struct ScannedFile {
    /// 相对路径 "2026/07/24/x.webp"。
    rel_path: String,
    filename: String,
    mime: &'static str,
    size_bytes: i64,
    width: i32,
    height: i32,
}

#[cfg(feature = "server")]
/// 递归收集 dir 下的图片文件（跳过以 `.` 开头的目录/文件）。
/// `out` 收集可读文件；`unreadable` 收集磁盘存在但尺寸读取失败的路径
/// （保护其 DB 行不被删除步骤误删——见 issue #30）。
/// 任一目录或目录项读取失败即返回出错路径：扫描不完整时后续删除步骤
/// 会把未扫到的素材当成已消失，不能把读取失败当作空目录。
fn walk_images(
    dir: &std::path::Path,
    base: &std::path::Path,
    out: &mut Vec<ScannedFile>,
    unreadable: &mut Vec<String>,
) -> Result<(), (std::path::PathBuf, std::io::Error)> {
    let entries = std::fs::read_dir(dir).map_err(|e| (dir.to_path_buf(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| (dir.to_path_buf(), e))?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk_images(&path, base, out, unreadable)?;
            continue;
        }
        let ext = name_str.rsplit('.').next().unwrap_or("");
        if !IMAGE_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            continue;
        }
        let Ok(rel) = path.strip_prefix(base) else {
            continue;
        };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        // 尺寸读 header（命中 IMAGE_DIMENSIONS_CACHE 时零 IO）；读不到说明文件损坏或
        // 格式不支持——记录路径但不删其 DB 行（issue #30：曾因跳过而误删大 WebP）。
        let Some((w, h)) = crate::api::image::get_image_dimensions(&rel_path) else {
            tracing::warn!("Rebuild: skip unreadable image {}", rel_path);
            unreadable.push(rel_path);
            continue;
        };
        let size_bytes = entry.metadata().map(|m| m.len() as i64).unwrap_or(0);
        let mime = match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "gif" => "image/gif",
            _ => "image/webp",
        };
        out.push(ScannedFile {
            rel_path,
            filename: name_str.to_string(),
            mime,
            size_bytes,
            width: w as i32,
            height: h as i32,
        });
    }
    Ok(())
}

admin_endpoint! {
    RebuildAssetsIndex, "rebuild_assets_index", rebuild_assets_index_request(headers);
    /// 全量重建素材索引。
    pub async fn rebuild_assets_index() -> Result<RebuildAssetsResponse, ApiError> {
        crate::api::auth::admin_user_request(headers).await?;
        rebuild_assets_index_impl().await
    }
}

/// 共享素材操作；调用方须先完成管理员鉴权。
#[cfg(feature = "server")]
pub(crate) async fn rebuild_assets_index_impl() -> Result<RebuildAssetsResponse, ApiError> {
    use crate::api::error::AppError;
    use crate::db::pool::get_conn;

    // 磁盘扫描 + header 尺寸读取是 IO 密集同步操作，移到阻塞线程池。
    let scan = tokio::task::spawn_blocking(|| {
        let base = std::path::Path::new("uploads");
        let mut files = Vec::new();
        let mut unreadable = Vec::new();
        walk_images(base, base, &mut files, &mut unreadable).map(|()| (files, unreadable))
    })
    .await
    .map_err(|_| AppError::Internal("素材扫描任务失败"))?;
    let (scanned, unreadable) = scan.map_err(|(path, e)| {
        tracing::error!("Rebuild: scan {} failed: {}", path.display(), e);
        AppError::Internal("素材目录读取失败，已中止重建")
    })?;

    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;

    // 1. upsert assets。xmax = 0 判别新插入（PG 系统列：新行 xmax 为 0）。
    //    ON CONFLICT 仅当技术字段（mime/size/width/height）实际变化时才更新（IS DISTINCT FROM），
    //    保证幂等重跑 updated = 0 且不覆盖 alt 和原始 filename（issue #31）。
    //    filename 仅在新插入时取磁盘文件名；已存在的行保留上传时记录的原始文件名。
    let mut inserted: i64 = 0;
    let mut updated: i64 = 0;
    for f in &scanned {
        // DO UPDATE 的 WHERE 不满足时不返回行（技术字段无变化），用 query_opt 区分三种结果。
        let asset_id = uuid::Uuid::new_v4();
        let row = tx
            .query_opt(
                "INSERT INTO assets (id, path, filename, mime, size_bytes, width, height) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) \
                ON CONFLICT (path) DO UPDATE SET \
                    mime = EXCLUDED.mime, \
                    size_bytes = EXCLUDED.size_bytes, \
                    width = EXCLUDED.width, \
                    height = EXCLUDED.height, \
                    updated_at = NOW() \
                WHERE assets.size_bytes IS DISTINCT FROM EXCLUDED.size_bytes \
                   OR assets.width IS DISTINCT FROM EXCLUDED.width \
                   OR assets.height IS DISTINCT FROM EXCLUDED.height \
                   OR assets.mime IS DISTINCT FROM EXCLUDED.mime \
                RETURNING (xmax = 0) AS was_inserted",
                &[
                    &asset_id,
                    &f.rel_path,
                    &f.filename,
                    &f.mime,
                    &f.size_bytes,
                    &f.width,
                    &f.height,
                ],
            )
            .await
            .map_err(AppError::tx)?;
        match row {
            Some(r) if r.get::<_, bool>("was_inserted") => inserted += 1,
            Some(_) => updated += 1,
            None => {} // 技术字段无变化，幂等跳过
        }
    }

    // 2. 删除文件已消失的 DB 行（refs 级联删）。
    //    排除集 = 可读文件 + 尺寸读取失败的文件（后者仍在磁盘上，
    //    不应误删——issue #30 的根因就是此处曾遗漏无法读尺寸的大 WebP）。
    let mut keep_paths: Vec<String> = scanned.iter().map(|f| f.rel_path.clone()).collect();
    keep_paths.extend(unreadable.iter().cloned());
    let removed = tx
        .execute(
            "DELETE FROM assets WHERE NOT (path = ANY($1))",
            &[&keep_paths],
        )
        .await
        .map_err(AppError::tx)?;

    // 3. 重建 asset_refs：全表扫 posts（含回收站——回收站文章的引用同样阻止删除）。
    let post_rows = tx
        .query("SELECT id, content_html, cover_image FROM posts", &[])
        .await
        .map_err(AppError::query)?;
    tx.execute("DELETE FROM asset_refs", &[])
        .await
        .map_err(AppError::tx)?;
    let mut ref_count: i64 = 0;
    for pr in &post_rows {
        let post_id: i32 = pr.get("id");
        let content_html: Option<String> = pr.get("content_html");
        let cover_image: Option<String> = pr.get("cover_image");
        let found = crate::api::posts::helpers::extract_asset_paths(
            content_html.as_deref().unwrap_or(""),
            cover_image.as_deref(),
        );
        if found.is_empty() {
            continue;
        }
        let n = tx
            .execute(
                "INSERT INTO asset_refs (asset_id, post_id) \
                 SELECT id, $1 FROM assets WHERE path = ANY($2) \
                 ON CONFLICT DO NOTHING",
                &[&post_id, &found],
            )
            .await
            .map_err(AppError::tx)?;
        ref_count += n as i64;
    }

    // 笔记所有快照（含回收站与历史）同样保护公开素材。补齐保存时尚未登记的图片。
    let note_rows = tx
        .query(
            "SELECT note_id,version,content_html FROM note_revisions",
            &[],
        )
        .await
        .map_err(AppError::query)?;
    tx.execute("DELETE FROM note_asset_refs", &[])
        .await
        .map_err(AppError::tx)?;
    for row in note_rows {
        let paths = crate::api::posts::helpers::extract_asset_paths(row.get("content_html"), None);
        if !paths.is_empty() {
            ref_count+=tx.execute("INSERT INTO note_asset_refs(note_id,version,asset_id) SELECT $1,$2,id FROM assets WHERE path=ANY($3) ON CONFLICT DO NOTHING",&[&row.get::<_,i32>("note_id"),&row.get::<_,i32>("version"),&paths]).await.map_err(AppError::tx)? as i64;
        }
    }

    // 评论（含回收站评论）同样保护素材；缺失素材静默跳过，与文章一致。
    let comment_rows = tx
        .query(
            "SELECT id, content_html FROM comments WHERE content_html IS NOT NULL",
            &[],
        )
        .await
        .map_err(AppError::query)?;
    tx.execute("DELETE FROM comment_asset_refs", &[])
        .await
        .map_err(AppError::tx)?;
    for row in comment_rows {
        let paths = crate::api::posts::helpers::extract_asset_paths(row.get("content_html"), None);
        if paths.is_empty() {
            continue;
        }
        let n = tx
            .execute(
                "INSERT INTO comment_asset_refs (comment_id, asset_id) \
                 SELECT $1, id FROM assets WHERE path = ANY($2) \
                 ON CONFLICT DO NOTHING",
                &[&row.get::<_, i64>("id"), &paths],
            )
            .await
            .map_err(AppError::tx)?;
        ref_count += n as i64;
    }

    // 用户与友链头像：URL 与素材路径完全相等才登记。
    tx.execute("DELETE FROM user_avatar_asset_refs", &[])
        .await
        .map_err(AppError::tx)?;
    ref_count += tx
        .execute(
            "INSERT INTO user_avatar_asset_refs (user_id, asset_id) \
             SELECT u.id, a.id FROM users u JOIN assets a ON u.avatar_url = '/uploads/' || a.path",
            &[],
        )
        .await
        .map_err(AppError::tx)? as i64;
    tx.execute("DELETE FROM friend_avatar_asset_refs", &[])
        .await
        .map_err(AppError::tx)?;
    ref_count += tx
        .execute(
            "INSERT INTO friend_avatar_asset_refs (friend_id, asset_id) \
             SELECT f.id, a.id FROM friend_links f \
             JOIN assets a ON f.avatar_url = '/uploads/' || a.path",
            &[],
        )
        .await
        .map_err(AppError::tx)? as i64;
    tx.commit().await.map_err(AppError::tx)?;

    let scanned_count = scanned.len() as i64;
    let skipped_count = unreadable.len() as i64;
    let message = if skipped_count > 0 {
        format!(
            "重建完成：扫描 {} 个文件，新增 {}，更新 {}，移除 {}，跳过 {} 个无法读取的文件（已保留）",
            scanned_count, inserted, updated, removed, skipped_count
        )
    } else {
        format!(
            "重建完成：扫描 {} 个文件，新增 {}，更新 {}，移除 {}",
            scanned_count, inserted, updated, removed
        )
    };
    Ok(RebuildAssetsResponse {
        success: true,
        message,
        scanned: scanned_count,
        inserted,
        updated,
        removed: removed as i64,
        ref_count,
        skipped: skipped_count,
    })
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::walk_images;

    /// 目录不可读（未挂载）必须报错，不能当成空扫描进而删除整张素材表。
    #[test]
    fn walk_images_fails_on_missing_directory() {
        let base =
            std::env::temp_dir().join(format!("ygg-rebuild-missing-{}", uuid::Uuid::new_v4()));
        let mut files = Vec::new();
        let mut unreadable = Vec::new();
        let (path, err) = walk_images(&base, &base, &mut files, &mut unreadable).unwrap_err();
        assert_eq!(path, base);
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}
