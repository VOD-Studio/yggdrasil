//! 文章模块内部辅助函数。
//!
//! 提供数据库行到 `Post` 模型的转换、标签同步与标签清洗等工具函数。

use crate::api::error::AppError;
use crate::models::post::{Post, PostListItem, PostStatus};
use crate::utils::text::{
    count_words, count_words_plain, reading_time, strip_markdown, summary_from_plain,
};

/// 将数据库行转换为轻量列表项 DTO。
///
/// 不包含 `content_md`/`content_html`；字数与阅读时长直接读取已持久化的列。
/// 同步函数，不依赖数据库连接。
pub(crate) fn row_to_post_list_item(row: &tokio_postgres::Row) -> PostListItem {
    let id: i32 = row.get("id");
    let status_str: String = row.get("status");
    let status = PostStatus::from_str(&status_str).unwrap_or(PostStatus::Draft);

    // 聚合标签并原地过滤空字符串（retain 避免 into_iter+filter+collect 的二次 Vec 分配）。
    let mut tags: Vec<String> = row.try_get::<_, Vec<String>>("tags").unwrap_or_default();
    tags.retain(|t| !t.is_empty());

    let word_count: i32 = row.get("word_count");
    let reading_time: i32 = row.get("reading_time");

    PostListItem {
        id,
        author_id: row.get("author_id"),
        title: row.get("title"),
        slug: row.get("slug"),
        summary: row.get("summary"),
        status,
        published_at: row.get("published_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        deleted_at: row.try_get("deleted_at").ok(),
        tags,
        cover_image: row.get("cover_image"),
        reading_time: reading_time.max(1) as u32,
        word_count: word_count.max(0) as u32,
    }
}

/// 将数据库行转换为完整文章详情。
///
/// 相比列表项额外包含上一篇/下一篇导航，
/// 并在 content_html 为空时重新渲染 Markdown 以兼容旧数据。
pub(crate) async fn row_to_post_full(row: &tokio_postgres::Row) -> Result<Post, AppError> {
    let id: i32 = row.get("id");
    let role_str: String = row.get("status");
    let status = PostStatus::from_str(&role_str).unwrap_or(PostStatus::Draft);

    // 聚合标签并原地过滤空字符串（retain 避免 into_iter+filter+collect 的二次 Vec 分配）。
    let mut tags: Vec<String> = row.try_get::<_, Vec<String>>("tags").unwrap_or_default();
    tags.retain(|t| !t.is_empty());

    // 解析上一篇/下一篇文章导航。
    let nav = |title_col, slug_col| -> Option<crate::models::post::PostNav> {
        let title = row.try_get::<_, String>(title_col).ok()?;
        let slug = row.try_get::<_, String>(slug_col).ok()?;
        Some(crate::models::post::PostNav { title, slug })
    };
    let prev_post = nav("prev_title", "prev_slug");
    let next_post = nav("next_title", "next_slug");

    // 读取正文与已持久化的字数/阅读时长；若列尚未回填（旧数据为 0），则现场计算。
    let content_md = row
        .get::<_, Option<String>>("content_md")
        .unwrap_or_default();
    let (word_count, reading_time) = post_reading_stats(row, &content_md);

    let content_html: Option<String> = row.get("content_html");
    let toc_html_row: Option<String> = row.get("toc_html");

    // 若数据库中未渲染 HTML（旧数据兼容），则现场渲染 Markdown。
    let (content_html, toc_html) = if let Some(html) = content_html {
        (html, toc_html_row)
    } else {
        // 旧数据 fallback 仍可能触发完整 Markdown/KaTeX/高亮渲染，
        // 必须移出 Tokio worker，避免单条旧文章阻塞其它请求。
        let md_for_render = content_md.clone();
        let rendered = tokio::task::spawn_blocking(move || {
            crate::api::markdown::render_markdown_enhanced(&md_for_render)
        })
        .await
        .map_err(|_| AppError::Internal("旧文章 Markdown 渲染任务失败"))?;
        (
            rendered.html,
            if rendered.toc_html.is_empty() {
                None
            } else {
                Some(rendered.toc_html)
            },
        )
    };

    Ok(Post {
        id,
        author_id: row.get("author_id"),
        title: row.get("title"),
        slug: row.get("slug"),
        summary: row.get("summary"),
        content_md,
        content_html: Some(content_html),
        status,
        published_at: row.get("published_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        deleted_at: row.try_get("deleted_at").ok(),
        tags,
        cover_image: row.get("cover_image"),
        reading_time,
        word_count,
        toc_html,
        prev_post,
        next_post,
    })
}

pub(super) fn post_reading_stats(row: &tokio_postgres::Row, content_md: &str) -> (u32, u32) {
    let stored_word_count: i32 = row.get("word_count");
    let stored_reading_time: i32 = row.get("reading_time");
    if stored_word_count > 0 && stored_reading_time > 0 {
        (stored_word_count as u32, stored_reading_time as u32)
    } else {
        let word_count = count_words(content_md);
        (word_count, reading_time(word_count))
    }
}

/// 在事务中批量同步新旧标签的差集。更新时调用方已锁定文章行。
pub(crate) async fn sync_tags(
    tx: &deadpool_postgres::Transaction<'_>,
    post_id: i32,
    tags: &[String],
    previous: &[(i32, String)],
) -> Result<(), AppError> {
    let removed: Vec<_> = previous
        .iter()
        .filter_map(|(id, name)| (!tags.contains(name)).then_some(*id))
        .collect();
    if !removed.is_empty() {
        let stmt = tx
            .prepare_cached("DELETE FROM post_tags WHERE post_id = $1 AND tag_id = ANY($2)")
            .await
            .map_err(AppError::tx)?;
        tx.execute(&stmt, &[&post_id, &removed])
            .await
            .map_err(AppError::tx)?;
    }

    let added: Vec<_> = tags
        .iter()
        .filter(|name| !previous.iter().any(|(_, old)| old == *name))
        .collect();
    if !added.is_empty() {
        let insert_tags = tx
            .prepare_cached(
                "INSERT INTO tags (name)
                 SELECT name FROM unnest($1::text[]) WITH ORDINALITY AS names(name, position)
                 ORDER BY position
                 ON CONFLICT (name) DO NOTHING",
            )
            .await
            .map_err(AppError::tx)?;
        tx.execute(&insert_tags, &[&added])
            .await
            .map_err(AppError::tx)?;
        // 单独一条语句读取已存在的标签，包括并发事务刚提交的同名标签。
        let insert_post_tags = tx
            .prepare_cached(
                "INSERT INTO post_tags (post_id, tag_id)
                 SELECT $1, id FROM tags WHERE name::text = ANY($2::text[])",
            )
            .await
            .map_err(AppError::tx)?;
        let inserted = tx
            .execute(&insert_post_tags, &[&post_id, &added])
            .await
            .map_err(AppError::tx)?;
        if inserted != added.len() as u64 {
            return Err(AppError::NotFound("标签不存在"));
        }
    }

    Ok(())
}

/// 清洗标签列表：去头尾空白、过滤空字符串并去重（保留原始顺序）。
pub(crate) fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tags.iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .filter(|t| seen.insert(t.to_lowercase()))
        .collect()
}
/// 稳定事务中的标签名称，避免比较差集后被并发重命名。
pub(crate) async fn lock_post_tags(
    client: &impl deadpool_postgres::GenericClient,
    post_id: i32,
) -> Result<Vec<(i32, String)>, AppError> {
    let rows = client
        .query(
            "SELECT t.name, t.id FROM tags t JOIN post_tags pt ON t.id = pt.tag_id
             WHERE pt.post_id = $1 ORDER BY t.id FOR SHARE OF t",
            &[&post_id],
        )
        .await
        .map_err(AppError::query)?;
    Ok(rows.iter().map(|r| (r.get(1), r.get(0))).collect())
}

#[cfg(test)]
pub(crate) async fn fetch_post_tags(
    client: &impl deadpool_postgres::GenericClient,
    post_id: i32,
) -> Result<Vec<String>, AppError> {
    Ok(lock_post_tags(client, post_id)
        .await?
        .into_iter()
        .map(|(_, name)| name)
        .collect())
}
/// 匹配 HTML/Markdown 中出现的本地上传图片路径，捕获组为相对路径
/// （如 `2026/07/24/153000.<uuid>.webp`，不含 /uploads/ 前缀与 query）。
/// 覆盖 blur-img 双层结构的 src 与 data-src。
static ASSET_PATH_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r#"/uploads/(\d{4}/\d{2}/\d{2}/[^\"'\s?#\)]+)"#)
        .expect("ASSET_PATH_RE 正则模式应在编译期通过校验")
});

/// 从文章 HTML 与封面 URL 中提取全部引用的本地上传图片相对路径（去重）。
///
/// 外链图（非 /uploads/ 路径）与无法识别的路径自然被忽略。
/// pub(crate)：重建素材索引（api::assets::rebuild）复用同一提取逻辑。
pub(crate) fn extract_asset_paths(content_html: &str, cover_image: Option<&str>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut paths: Vec<String> = if content_html.contains("/uploads/") {
        ASSET_PATH_RE
            .captures_iter(content_html)
            .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
            .filter(|p| seen.insert(p.clone()))
            .collect()
    } else {
        Vec::new()
    };
    if let Some(cover) = cover_image {
        if let Some(rel) = cover
            .strip_prefix("/uploads/")
            .map(|p| p.split('?').next().unwrap_or(p))
        {
            if seen.insert(rel.to_string()) {
                paths.push(rel.to_string());
            }
        }
    }
    paths
}

/// 在事务中同步文章的素材引用关联（asset_refs）。
///
/// 删除旧关联，再按 content_html + cover_image 中出现的 /uploads/ 路径重建。
/// 未登记到 assets 表的路径（如回填前的旧图）静默跳过，由重建索引兜底。
pub(crate) async fn sync_asset_refs(
    tx: &deadpool_postgres::Transaction<'_>,
    post_id: i32,
    content_html: &str,
    cover_image: Option<&str>,
) -> Result<(), AppError> {
    let del_stmt = tx
        .prepare_cached("DELETE FROM asset_refs WHERE post_id = $1")
        .await
        .map_err(AppError::tx)?;
    tx.execute(&del_stmt, &[&post_id])
        .await
        .map_err(AppError::tx)?;

    let paths = extract_asset_paths(content_html, cover_image);
    if !paths.is_empty() {
        // 先按主键升序以 FOR KEY SHARE 锁定素材行，消除与并发保存或孤儿清理的锁序死锁。
        let lock_stmt = tx
            .prepare_cached("SELECT id FROM assets WHERE path = ANY($1) ORDER BY id FOR KEY SHARE")
            .await
            .map_err(AppError::tx)?;
        let asset_ids: Vec<uuid::Uuid> = tx
            .query(&lock_stmt, &[&paths])
            .await
            .map_err(AppError::tx)?
            .into_iter()
            .map(|row| row.get(0))
            .collect();
        if !asset_ids.is_empty() {
            let ins_stmt = tx
                .prepare_cached(
                    "INSERT INTO asset_refs (asset_id, post_id) \
                     SELECT id, $1 FROM unnest($2::uuid[]) AS id \
                     ON CONFLICT DO NOTHING",
                )
                .await
                .map_err(AppError::tx)?;
            tx.execute(&ins_stmt, &[&post_id, &asset_ids])
                .await
                .map_err(AppError::tx)?;
        }
    }
    Ok(())
}

/// Markdown 渲染 + 度量派生的完整结果。
///
/// `auto_summary` 为正文自动摘要（非用户填写值），调用方负责与用户 summary 合并。
/// `word_count` / `reading_time` 已转为 `i32` 以直接绑定 SQL 参数。
pub(crate) struct RenderedFields {
    pub content_html: String,
    pub toc_html: Option<String>,
    pub auto_summary: String,
    pub status: PostStatus,
    pub cover_image: Option<String>,
    pub word_count: i32,
    pub reading_time: i32,
}

/// 渲染 Markdown 并派生全部度量字段。
///
/// 收敛 create / update / MCP 写操作中重复的「spawn_blocking 渲染 → 7 步派生」：
/// content_html、toc_html（空则 None）、auto_summary、status（from_str 回退 Draft）、
/// cover_image（trim 后非空则保留）、word_count、reading_time。
pub(crate) async fn render_post_fields(
    content_md: &str,
    status_str: &str,
    cover_image: Option<&str>,
) -> Result<RenderedFields, AppError> {
    let md_for_render = content_md.to_string();
    let (rendered, word_count, auto_summary) = tokio::task::spawn_blocking(move || {
        let rendered = crate::api::markdown::render_markdown_enhanced(&md_for_render);
        // 仅执行一次 strip_markdown，同时派生字数与自动摘要。
        let plain = strip_markdown(&md_for_render);
        let word_count = count_words_plain(&plain);
        let auto_summary = summary_from_plain(&plain);
        (rendered, word_count, auto_summary)
    })
    .await
    .map_err(|_| AppError::Internal("Markdown 渲染任务失败"))?;

    let toc_html = if rendered.toc_html.is_empty() {
        None
    } else {
        Some(rendered.toc_html)
    };
    let reading_time = reading_time(word_count);
    let status = PostStatus::from_str(status_str).unwrap_or(PostStatus::Draft);
    let cover_image = cover_image
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(RenderedFields {
        content_html: rendered.html,
        toc_html,
        auto_summary,
        status,
        cover_image,
        word_count: word_count as i32,
        reading_time: reading_time as i32,
    })
}

/// 渲染 Markdown 并仅派生重建所需的最小字段。
///
/// rebuild 仅需 content_html / toc_html / word_count / reading_time，
/// 不计算 summary / status / cover_image，避免无谓开销。
pub(crate) async fn render_post_fields_minimal(
    content_md: &str,
) -> Result<(String, Option<String>, i32, i32), AppError> {
    let md_for_render = content_md.to_string();
    let (rendered, word_count) = tokio::task::spawn_blocking(move || {
        let rendered = crate::api::markdown::render_markdown_enhanced(&md_for_render);
        let word_count = count_words(&md_for_render);
        (rendered, word_count)
    })
    .await
    .map_err(|_| AppError::Internal("Markdown 渲染任务失败"))?;

    let toc_html = if rendered.toc_html.is_empty() {
        None
    } else {
        Some(rendered.toc_html)
    };
    let reading_time = reading_time(word_count);

    Ok((
        rendered.html,
        toc_html,
        word_count as i32,
        reading_time as i32,
    ))
}

#[cfg(test)]
mod tests {
    use super::{clean_tags, extract_asset_paths};

    #[test]
    fn clean_tags_trims_whitespace() {
        let input = vec!["  rust ".to_string(), "\t\nwasm\t".to_string()];
        assert_eq!(
            clean_tags(&input),
            vec!["rust".to_string(), "wasm".to_string()]
        );
    }

    #[test]
    fn clean_tags_filters_empty_strings() {
        let input = vec![
            "".to_string(),
            "  ".to_string(),
            "\t".to_string(),
            "valid".to_string(),
        ];
        assert_eq!(clean_tags(&input), vec!["valid".to_string()]);
    }

    #[test]
    fn clean_tags_removes_duplicates_case_insensitive() {
        let input = vec![
            "rust".to_string(),
            "  rust  ".to_string(),
            "Rust".to_string(),
            "wasm".to_string(),
        ];
        assert_eq!(
            clean_tags(&input),
            vec!["rust".to_string(), "wasm".to_string()]
        );
    }

    #[test]
    fn clean_tags_keeps_already_clean_input() {
        let input = vec!["rust".to_string(), "wasm".to_string(), "dioxus".to_string()];
        assert_eq!(
            clean_tags(&input),
            vec!["rust".to_string(), "wasm".to_string(), "dioxus".to_string()]
        );
    }

    // —— extract_asset_paths ——

    #[test]
    fn extract_asset_paths_from_blur_img_html() {
        // blur-img 双层结构：src 带 ?w=20，data-src 带 ?w=800，同一张图只应提取一次。
        let html = r#"<span class="blur-img"><img class="blur-img-placeholder" src="/uploads/2026/07/24/a.webp?w=20"><img class="blur-img-full" data-src="/uploads/2026/07/24/a.webp?w=800"></span>"#;
        assert_eq!(
            extract_asset_paths(html, None),
            vec!["2026/07/24/a.webp".to_string()]
        );
    }

    #[test]
    fn extract_asset_paths_multiple_and_cover() {
        let html = r#"<p><img src="/uploads/2026/07/24/a.webp"></p><p><img src="/uploads/2026/06/01/b.png?w=800"></p><p><img src="https://cdn.example.com/x.webp"></p>"#;
        let paths = extract_asset_paths(html, Some("/uploads/2026/07/24/cover.jpg?w=600"));
        assert_eq!(paths.len(), 3);
        assert!(paths.contains(&"2026/07/24/a.webp".to_string()));
        assert!(paths.contains(&"2026/06/01/b.png".to_string()));
        assert!(paths.contains(&"2026/07/24/cover.jpg".to_string()));
    }

    #[test]
    fn extract_asset_paths_cover_dedup_and_external() {
        // 封面与正文同图时去重；外链封面不产生路径。
        let html = r#"<img src="/uploads/2026/07/24/a.webp">"#;
        assert_eq!(
            extract_asset_paths(html, Some("/uploads/2026/07/24/a.webp")),
            vec!["2026/07/24/a.webp".to_string()]
        );
        assert!(extract_asset_paths(html, Some("https://example.com/c.webp")).len() == 1);
        assert!(extract_asset_paths(html, None).len() == 1);
    }

    #[test]
    fn extract_asset_paths_empty() {
        assert!(extract_asset_paths("<p>no image</p>", None).is_empty());
    }
}
