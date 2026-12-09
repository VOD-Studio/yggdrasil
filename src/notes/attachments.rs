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
    for cap in MEDIA.captures_iter(html) {
        let attachment = uuid::Uuid::parse_str(&cap[1])
            .map_err(|_| AppError::BadRequest("图片地址无效".into()))?;
        let changed = tx.execute("INSERT INTO note_revision_attachments(note_id,version,attachment_id)
            SELECT $1,$2,id FROM note_attachments WHERE id=$3 AND owner_id=$4 ON CONFLICT DO NOTHING", &[&id,&version,&attachment,&owner_id]).await.map_err(AppError::tx)?;
        if changed == 0 {
            let exists: bool = tx.query_one("SELECT EXISTS(SELECT 1 FROM note_revision_attachments WHERE note_id=$1 AND version=$2 AND attachment_id=$3)", &[&id,&version,&attachment]).await.map_err(AppError::query)?.get(0);
            if !exists {
                return Err(AppError::Forbidden("图片不存在或不属于当前账号"));
            }
        }
    }
    for path in crate::api::posts::helpers::extract_asset_paths(html, None) {
        tx.execute("INSERT INTO note_asset_refs(note_id,version,asset_id) SELECT $1,$2,id FROM assets WHERE path=$3 ON CONFLICT DO NOTHING", &[&id,&version,&path]).await.map_err(AppError::tx)?;
    }
    Ok(())
}
