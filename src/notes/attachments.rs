//! 在笔记修订事务内同步私密附件与公共素材引用。

use crate::api::error::AppError;

pub async fn sync_refs(
    tx: &deadpool_postgres::Transaction<'_>,
    owner_id: i32,
    id: i32,
    version: i32,
    html: &str,
) -> Result<(), AppError> {
    static MEDIA: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        // 输入已由 Markdown 渲染器清洗并序列化为双引号 HTML 属性。
        // 只把真正的本站图片 / 链接视为引用，代码示例和外站同路径不能开放私密图片。
        regex::Regex::new(
            r#"<(?:img|a)\b[^>]*\s(?:src|href)="/note-media/([0-9a-fA-F-]{36})(?:[?#][^"]*)?""#,
        )
        .expect("note media regex")
    });
    let mut attachment_ids: Vec<uuid::Uuid> = Vec::new();
    for cap in MEDIA.captures_iter(html) {
        let attachment = uuid::Uuid::parse_str(&cap[1])
            .map_err(|_| AppError::BadRequest("图片地址无效".into()))?;
        attachment_ids.push(attachment);
    }
    attachment_ids.sort_unstable();
    attachment_ids.dedup();
    if !attachment_ids.is_empty() {
        // 按主键升序加 FOR KEY SHARE 锁，既一次性核对归属权，又避免与并发清理产生锁序死锁。
        let owned: Vec<uuid::Uuid> = tx
            .query(
                "SELECT id FROM note_attachments WHERE id = ANY($1) AND owner_id = $2 ORDER BY id FOR KEY SHARE",
                &[&attachment_ids, &owner_id],
            )
            .await
            .map_err(AppError::tx)?
            .into_iter()
            .map(|row| row.get(0))
            .collect();
        if owned.len() != attachment_ids.len() {
            return Err(AppError::Forbidden("图片不存在或不属于当前账号"));
        }
        tx.execute(
            "INSERT INTO note_revision_attachments(note_id, version, attachment_id) \
             SELECT $1, $2, id FROM unnest($3::uuid[]) AS id ON CONFLICT DO NOTHING",
            &[&id, &version, &owned],
        )
        .await
        .map_err(AppError::tx)?;
    }
    let asset_paths = crate::api::posts::helpers::extract_asset_paths(html, None);
    if !asset_paths.is_empty() {
        let asset_ids: Vec<uuid::Uuid> = tx
            .query(
                "SELECT id FROM assets WHERE path = ANY($1) ORDER BY id FOR KEY SHARE",
                &[&asset_paths],
            )
            .await
            .map_err(AppError::tx)?
            .into_iter()
            .map(|row| row.get(0))
            .collect();
        if !asset_ids.is_empty() {
            tx.execute(
                "INSERT INTO note_asset_refs(note_id, version, asset_id) \
                 SELECT $1, $2, id FROM unnest($3::uuid[]) AS id ON CONFLICT DO NOTHING",
                &[&id, &version, &asset_ids],
            )
            .await
            .map_err(AppError::tx)?;
        }
    }
    Ok(())
}
