//! 各入口共用的笔记规则；所有读取在 SQL 层选择已授权的版本。
use chrono::{DateTime, Utc};

use crate::api::error::AppError;
use crate::db::pool::get_conn;
use crate::models::note::*;
use crate::models::public_note::PublicNote;

#[derive(Clone)]
pub enum Access {
    Public,
    Owner(i32),
    Knowledge {
        owner_id: i32,
        notebook_ids: Option<Vec<i32>>,
    },
}

impl Access {
    fn revision(&self) -> &'static str {
        match self {
            Self::Public => "published_version",
            Self::Owner(_) => "version",
            Self::Knowledge { .. } => "knowledge_version",
        }
    }
    fn owner(&self) -> Option<i32> {
        match self {
            Self::Public => None,
            Self::Owner(id) => Some(*id),
            Self::Knowledge { owner_id, .. } => Some(*owner_id),
        }
    }
    fn books(&self) -> Option<Vec<i32>> {
        match self {
            Self::Knowledge { notebook_ids, .. } => notebook_ids.clone(),
            _ => None,
        }
    }
}

fn note_kind(row: &tokio_postgres::Row) -> NoteKind {
    if row.get::<_, &str>("kind") == "topic" {
        NoteKind::Topic
    } else {
        NoteKind::Moment
    }
}

fn note_sections(toc_html: &str) -> u32 {
    let total = crate::utils::toc::toc_sections(toc_html, 0).total;
    u32::try_from(total).unwrap_or(u32::MAX)
}

fn map_note(row: &tokio_postgres::Row, access: &Access) -> Note {
    let admin = matches!(access, Access::Owner(_));
    let toc_html: String = row.get("toc_html");
    let sections = note_sections(&toc_html);
    Note {
        id: row.get("id"),
        slug: row.get("slug"),
        version: row.get("revision"),
        kind: note_kind(row),
        title: row.get("title"),
        content_md: row.get("content_md"),
        content_html: row.get("content_html"),
        toc_html,
        summary: row.get("summary"),
        tags: row.get("tags"),
        created_at: row.get("created_at"),
        updated_at: row.get("revision_at"),
        published_at: row.get("published_at"),
        published_version: if admin {
            row.get("published_version")
        } else {
            None
        },
        knowledge_version: if admin {
            row.get("knowledge_version")
        } else {
            None
        },
        deleted_at: if admin { row.get("deleted_at") } else { None },
        notebook_ids: row.get("notebook_ids"),
        sections,
    }
}

const COLUMNS: &str = "n.id, n.slug, n.created_at, n.published_at, n.published_version,
    n.knowledge_version, n.deleted_at, r.version AS revision, r.kind, r.title,
    r.content_md, r.content_html, r.toc_html, r.summary, r.tags, r.created_at AS revision_at";

// 笔记本本身的可见性也参与过滤，公开结果不泄露私密笔记本的 ID。
const BOOK_IDS: &str =
    "ARRAY(SELECT b.id FROM notebooks b JOIN notebook_notes bn ON bn.notebook_id=b.id
    WHERE bn.note_id=n.id AND ($1::int IS NOT NULL OR (b.is_public AND b.archived_at IS NULL))
      AND ($2::int[] IS NULL OR b.id=ANY($2)) ORDER BY b.id) AS notebook_ids";

pub async fn list(access: Access, filter: NoteFilter) -> Result<NotePage, AppError> {
    // 列表仅短随记携带 HTML；长文按需读取。主题笔记的目录只用于计算小节数。
    let columns = COLUMNS.replace("r.content_md, r.content_html, r.toc_html", "''::text AS content_md, CASE WHEN r.kind='moment' AND length(r.content_md)<=2000 THEN r.content_html ELSE '' END AS content_html, CASE WHEN r.kind='topic' THEN r.toc_html ELSE '' END AS toc_html");
    let rows = list_rows(&access, &filter, &columns, BOOK_IDS, None).await?;
    let total = rows.first().map_or(0, |row| row.get("note_count"));
    let notes = rows
        .iter()
        .filter(|r| r.get::<_, Option<i32>>("id").is_some())
        .map(|r| Note {
            toc_html: String::new(),
            ..map_note(r, &access)
        })
        .collect();
    Ok(NotePage { notes, total })
}

pub(crate) struct OwnerNoteRow {
    pub(crate) id: i32,
    pub(crate) version: i32,
    pub(crate) kind: NoteKind,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    pub(crate) books: Vec<String>,
    pub(crate) published_version: Option<i32>,
    pub(crate) knowledge_version: Option<i32>,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) deleted_at: Option<DateTime<Utc>>,
}

/// 管理列表只读取可见的摘要字段和操作所需的工作稿版本。
pub(crate) async fn owner_note_rows(
    owner: i32,
    filter: &NoteFilter,
) -> Result<(Vec<OwnerNoteRow>, i64), AppError> {
    let rows = list_rows(
        &Access::Owner(owner),
        filter,
        "n.id, r.version AS revision, r.kind, r.title, r.summary, r.tags,
         n.published_version, n.knowledge_version, r.created_at AS revision_at, n.deleted_at",
        "ARRAY(SELECT b.title FROM notebooks b JOIN notebook_notes bn ON bn.notebook_id=b.id
         WHERE bn.note_id=n.id AND b.owner_id=$1 ORDER BY b.id) AS book_titles",
        None,
    )
    .await?;
    let total = rows.first().map_or(0, |row| row.get("note_count"));
    let notes = rows
        .iter()
        .filter_map(|row| {
            let id = row.get::<_, Option<i32>>("id")?;
            let kind = note_kind(row);
            Some(OwnerNoteRow {
                id,
                version: row.get("revision"),
                kind,
                title: display_title(kind, row.get("title"), row.get("summary")),
                tags: row.get("tags"),
                books: row.get("book_titles"),
                published_version: row.get("published_version"),
                knowledge_version: row.get("knowledge_version"),
                updated_at: row.get("revision_at"),
                deleted_at: row.get("deleted_at"),
            })
        })
        .collect();
    Ok((notes, total))
}

#[derive(serde::Serialize)]
pub(crate) struct OwnerNotebookOption {
    pub(crate) id: i32,
    pub(crate) title: String,
    archived_at: Option<DateTime<Utc>>,
}

/// 后台的笔记本选项包含归档笔记本，顺序与管理列表相同。
pub(crate) async fn owner_notebook_options(
    owner: i32,
) -> Result<Vec<OwnerNotebookOption>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let rows = client
        .query(
            "SELECT id, title, archived_at FROM notebooks WHERE owner_id=$1 ORDER BY updated_at DESC, id DESC",
            &[&owner],
        )
        .await
        .map_err(AppError::query)?;
    Ok(rows
        .into_iter()
        .map(|row| OwnerNotebookOption {
            id: row.get("id"),
            title: row.get("title"),
            archived_at: row.get("archived_at"),
        })
        .collect())
}

pub async fn notebook_candidates(
    owner_id: i32,
    book: i32,
    query: String,
    page: i32,
    only_missing: bool,
) -> Result<NotebookCandidates, AppError> {
    let rows = list_rows(
        &Access::Owner(owner_id),
        &NoteFilter {
            query,
            page,
            ..Default::default()
        },
        "n.id, r.kind, r.title, r.summary, n.published_version IS NOT NULL AS published",
        BOOK_IDS,
        only_missing.then_some(book),
    )
    .await?;
    let total = rows.first().map_or(0, |row| row.get("note_count"));
    let notes = rows
        .iter()
        .filter_map(|row| {
            let id = row.get::<_, Option<i32>>("id")?;
            let kind = note_kind(row);
            let books: Vec<i32> = row.get("notebook_ids");
            Some(NotebookCandidate {
                id,
                title: display_title(kind, row.get("title"), row.get("summary")),
                kind,
                published: row.get("published"),
                joined: books.contains(&book),
                at_limit: books.len() >= MAX_NOTEBOOKS_PER_NOTE,
            })
        })
        .collect();
    Ok(NotebookCandidates { notes, total })
}

async fn list_rows(
    access: &Access,
    filter: &NoteFilter,
    columns: &str,
    book_values: &str,
    exclude_book: Option<i32>,
) -> Result<Vec<tokio_postgres::Row>, AppError> {
    if filter.query.chars().count() > 200 {
        return Err(AppError::BadRequest("搜索内容不能超过 200 字".into()));
    }
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let offset = i64::from(filter.page.clamp(1, 100_000) - 1) * i64::from(NOTES_PER_PAGE);

    let wrap_page = |matching_cte: &str, order_cols: &str, offset_param: &str| {
        format!(
            "WITH matching AS MATERIALIZED ({matching_cte}), result_page AS (
                 SELECT * FROM matching ORDER BY {order_cols} LIMIT {NOTES_PER_PAGE} OFFSET {offset_param}
             )
             SELECT {columns}, {book_values}, totals.note_count
             FROM (SELECT COUNT(*) AS note_count FROM matching) totals
             LEFT JOIN result_page p ON true
             LEFT JOIN notes n ON n.id=p.id
             LEFT JOIN note_revisions r ON r.note_id=p.id AND r.version=p.version
             ORDER BY {order_cols_p}"
            , order_cols_p = order_cols
                .split(", ")
                .map(|c| format!("p.{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    // 公开无筛选笔记流高频入口（/notes 首屏与分页）：剥离未使用的 ILIKE/trgm/EXISTS 谓词并复用预编译语句。
    if matches!(access, Access::Public)
        && filter.query.trim().is_empty()
        && filter.kind.is_none()
        && filter.notebook_id.is_none()
        && filter.tag.is_empty()
        && exclude_book.is_none()
    {
        let sql = wrap_page(
            "SELECT n.id, r.version, r.created_at
             FROM notes n
             JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
             WHERE n.deleted_at IS NULL",
            "created_at DESC, id DESC",
            "$3::bigint",
        );
        let stmt = client.prepare_cached(&sql).await.map_err(AppError::query)?;
        let none_owner: Option<i32> = None;
        let none_books: Option<Vec<i32>> = None;
        return client
            .query(&stmt, &[&none_owner, &none_books, &offset])
            .await
            .map_err(AppError::query);
    }

    let owner = access.owner();
    let books = access.books();
    let trash = matches!(access, Access::Owner(_)) && filter.trash;
    let (published, knowledge) = if matches!(access, Access::Owner(_)) {
        (filter.published, filter.knowledge)
    } else {
        (None, None)
    };
    let query = crate::utils::server::escape_like_pattern(filter.query.trim());
    let kind = filter.kind.map(|k| k.as_str());
    // 标签的表达式索引先筛候选，再按单个标签复核，排除跨标签边界的匹配。
    let predicate = format!("FROM notes n JOIN note_revisions r ON r.note_id=n.id AND r.version=n.{}
        WHERE ($1::int IS NULL OR n.owner_id=$1)
        AND ($2::int[] IS NULL OR EXISTS (SELECT 1 FROM notebook_notes bn WHERE bn.note_id=n.id AND bn.notebook_id=ANY($2)))
        AND (n.deleted_at IS NOT NULL)=$3
        AND ($4='' OR r.search_text ILIKE '%' || $4 || '%' ESCAPE '\\'
            OR (note_tags_search_text(r.tags) ILIKE '%' || $4 || '%' ESCAPE '\\'
                AND EXISTS (SELECT 1 FROM unnest(r.tags) tag WHERE tag ILIKE '%' || $4 || '%' ESCAPE '\\')))
        AND ($5::text IS NULL OR r.kind=$5)
        AND ($6::int IS NULL OR EXISTS (SELECT 1 FROM notebook_notes bn JOIN notebooks b ON b.id=bn.notebook_id WHERE bn.note_id=n.id AND b.id=$6 AND ($1::int IS NOT NULL OR (b.is_public AND b.archived_at IS NULL))))
        AND ($7='' OR $7=ANY(r.tags))
        AND ($8::bool IS NULL OR (n.published_version IS NOT NULL)=$8)
        AND ($9::bool IS NULL OR (n.knowledge_version IS NOT NULL)=$9)
        AND ($11::int IS NULL OR NOT EXISTS (SELECT 1 FROM notebook_notes bn WHERE bn.note_id=n.id AND bn.notebook_id=$11))", access.revision());
    let params: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
        &owner,
        &books,
        &trash,
        &query,
        &kind,
        &filter.notebook_id,
        &filter.tag,
        &published,
        &knowledge,
        &offset,
        &exclude_book,
    ];
    // 计数和分页共用一次过滤，只保留键和排序字段，最后读取当前页的正文与目录。
    // 空页也保留计数行，给超出末页的请求返回准确总数。
    let sql = wrap_page(
        &format!(
            "SELECT n.id, r.version, r.created_at,
                CASE WHEN $6::int IS NOT NULL THEN (SELECT position FROM notebook_notes WHERE notebook_id=$6 AND note_id=n.id) END AS position,
                CASE WHEN $4<>'' THEN word_similarity($4, r.search_text) END AS similarity
            {predicate}"
        ),
        "position, similarity DESC, created_at DESC, id DESC",
        "$10",
    );
    client.query(&sql, params).await.map_err(AppError::query)
}

const NOTEBOOK_PAGE_SIZE: i64 = 20;

pub(crate) fn notebook_entries_offset(page: i32) -> i64 {
    i64::from(page.clamp(1, 100_000) - 1) * NOTEBOOK_PAGE_SIZE
}

pub async fn list_notebook_entries(id: i32, page: i32) -> Result<NotebookPageEntries, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let offset = notebook_entries_offset(page);
    // 总数和当前页共用一次筛选与同一份快照；空页仍返回总数。
    let stmt = client
        .prepare_cached(&format!(
            "WITH matching AS MATERIALIZED (
                 SELECT n.id, r.version, r.created_at, bn.position
                 FROM notebook_notes bn
                 JOIN notebooks b ON b.id=bn.notebook_id
                 JOIN notes n ON n.id=bn.note_id
                 JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
                 WHERE b.id=$1::int AND b.is_public AND b.archived_at IS NULL AND n.deleted_at IS NULL
             ), result_page AS (
                 SELECT * FROM matching ORDER BY position, created_at DESC, id DESC
                 LIMIT {NOTEBOOK_PAGE_SIZE} OFFSET $2::bigint
             )
             SELECT p.id, n.slug, r.kind, r.title, r.summary, p.created_at, totals.total,
                    CASE WHEN r.kind='topic' THEN r.toc_html ELSE '' END AS toc_html
             FROM (SELECT COUNT(*) AS total FROM matching) totals
             LEFT JOIN result_page p ON true
             LEFT JOIN notes n ON n.id=p.id
             LEFT JOIN note_revisions r ON r.note_id=p.id AND r.version=p.version
             ORDER BY p.position, p.created_at DESC, p.id DESC"
        ))
        .await
        .map_err(AppError::query)?;
    let rows = client
        .query(&stmt, &[&id, &offset])
        .await
        .map_err(AppError::query)?;
    let (notes, total) = crate::api::posts::queries::split_page_rows(&rows, |row| NotebookNote {
        id: row.get("id"),
        slug: row.get("slug"),
        kind: note_kind(row),
        title: row.get("title"),
        summary: row.get("summary"),
        sections: note_sections(row.get("toc_html")),
        updated_at: row.get("created_at"),
    });
    Ok(NotebookPageEntries { notes, total })
}

/// 首页沿用公开列表的版本和排序，只读取前四条所需的字段。
pub async fn recent_public() -> Result<Vec<RecentNote>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let stmt = client
        .prepare_cached(
            "SELECT n.slug, r.kind, r.title, r.summary,
                    COALESCE(n.published_at, r.created_at) AS date
             FROM notes n JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
             WHERE n.deleted_at IS NULL
             ORDER BY r.created_at DESC, n.id DESC LIMIT 4",
        )
        .await
        .map_err(AppError::query)?;
    let rows = client.query(&stmt, &[]).await.map_err(AppError::query)?;
    Ok(rows
        .iter()
        .map(|row| RecentNote {
            slug: row.get("slug"),
            title: display_title(note_kind(row), row.get("title"), row.get("summary")),
            date: row.get("date"),
        })
        .collect())
}

/// 公开笔记的类型计数与常用标签（只看已发布的版本）。
pub async fn stats(tag_limit: i64) -> Result<NoteStats, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let stmt = client
        .prepare_cached(
            "WITH published AS MATERIALIZED (
                 SELECT r.kind, r.tags FROM notes n
                 JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
                 WHERE n.deleted_at IS NULL
             ), kinds AS (
                 SELECT COUNT(*) FILTER (WHERE kind='moment') AS moments,
                        COUNT(*) FILTER (WHERE kind='topic') AS topics
                 FROM published
             ), popular AS (
                 SELECT tag, COUNT(*) AS note_count FROM published, unnest(tags) tag
                 GROUP BY tag ORDER BY note_count DESC, tag LIMIT $1
             )
             SELECT kinds.moments, kinds.topics, popular.tag, popular.note_count
             FROM kinds LEFT JOIN popular ON TRUE
             ORDER BY popular.note_count DESC, popular.tag",
        )
        .await
        .map_err(AppError::query)?;
    let rows = client
        .query(&stmt, &[&tag_limit])
        .await
        .map_err(AppError::query)?;
    Ok(NoteStats {
        moments: rows[0].get("moments"),
        topics: rows[0].get("topics"),
        tags: rows
            .iter()
            .filter_map(|r| {
                r.get::<_, Option<String>>("tag")
                    .map(|tag| (tag, r.get("note_count")))
            })
            .collect(),
    })
}

/// 阅读页的笔记本上下文。只考虑公开且未归档的笔记本，同级只列已发布的笔记；
/// 本篇未发布、不属于任何候选笔记本或无法确定笔记本时返回 `None`。
pub async fn context(slug: &str, requested: Option<i32>) -> Result<Option<NoteContext>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let candidates: Vec<i32> = client
        .query(
            "SELECT b.id FROM notebooks b
             JOIN notebook_notes bn ON bn.notebook_id=b.id JOIN notes n ON n.id=bn.note_id
             WHERE n.slug=$1 AND n.deleted_at IS NULL AND n.published_version IS NOT NULL
               AND b.is_public AND b.archived_at IS NULL
             ORDER BY b.id",
            &[&slug],
        )
        .await
        .map_err(AppError::query)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let Some(book) = choose_notebook(&candidates, requested) else {
        return Ok(None);
    };
    let siblings = client
        .query(
            "SELECT n.slug, r.kind, r.title, r.summary FROM notebook_notes bn
             JOIN notes n ON n.id=bn.note_id
             JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
             WHERE bn.notebook_id=$1 AND n.deleted_at IS NULL
             ORDER BY bn.position, n.id",
            &[&book],
        )
        .await
        .map_err(AppError::query)?
        .iter()
        .map(|r| {
            let kind = if r.get::<_, &str>(1) == "topic" {
                NoteKind::Topic
            } else {
                NoteKind::Moment
            };
            NoteLink {
                slug: r.get(0),
                title: display_title(kind, r.get(2), r.get(3)),
            }
        })
        .collect();
    let Some(notebook) = query_notebooks(&client, Access::Public, Some(book))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    Ok(NoteContext::locate(notebook, siblings, slug))
}

pub async fn get(
    access: Access,
    id: Option<i32>,
    slug: Option<String>,
    version: Option<i32>,
) -> Result<Note, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    query_note(&client, access, id, slug, version, COLUMNS).await
}

/// 首屏编辑器只读取工作稿 Markdown，渲染结果在请求预览时单独读取。
pub(crate) async fn get_editable_note(owner: i32, id: i32) -> Result<Note, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let columns = COLUMNS.replacen(
        "r.content_html, r.toc_html",
        "''::text AS content_html, ''::text AS toc_html",
        1,
    );
    query_note(
        &client,
        Access::Owner(owner),
        Some(id),
        None,
        None,
        &columns,
    )
    .await
}

async fn query_note(
    client: &tokio_postgres::Client,
    access: Access,
    id: Option<i32>,
    slug: Option<String>,
    version: Option<i32>,
    columns: &str,
) -> Result<Note, AppError> {
    let owner = access.owner();
    let books = access.books();
    let requested = if matches!(access, Access::Owner(_)) {
        version
    } else {
        None
    };
    let sql = format!("SELECT {columns}, {BOOK_IDS} FROM notes n
        JOIN note_revisions r ON r.note_id=n.id AND r.version=COALESCE($5, n.{})
        WHERE ($1::int IS NULL OR n.owner_id=$1)
        AND ($2::int[] IS NULL OR EXISTS (SELECT 1 FROM notebook_notes bn WHERE bn.note_id=n.id AND bn.notebook_id=ANY($2)))
        AND (($3::int IS NOT NULL AND n.id=$3) OR ($4::text IS NOT NULL AND n.slug=$4))
        AND (n.deleted_at IS NULL OR $6)", access.revision());
    let row = client
        .query_opt(
            &sql,
            &[
                &owner,
                &books,
                &id,
                &slug,
                &requested,
                &matches!(access, Access::Owner(_)),
            ],
        )
        .await
        .map_err(AppError::query)?
        .ok_or(AppError::NotFound("笔记不存在或无权访问"))?;
    Ok(map_note(&row, &access))
}

/// 公开详情查询：仅选展示列，不读 `content_md` 与内部版本号；可见性谓词与
/// `get(Access::Public, ..)` 保持一致（调整时须同步两侧并重跑 `notes_database_workflow`）。
pub async fn get_public(slug: &str) -> Result<PublicNote, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let stmt = client
        .prepare_cached(
            "SELECT n.id, n.slug, r.version AS revision, r.kind, r.title, r.summary,
                r.tags, r.content_html, r.toc_html,
                r.created_at AS revision_at, n.created_at
            FROM notes n
            JOIN note_revisions r ON r.note_id=n.id AND r.version=n.published_version
            WHERE n.slug=$1 AND n.deleted_at IS NULL",
        )
        .await
        .map_err(AppError::query)?;
    let row = client
        .query_opt(&stmt, &[&slug])
        .await
        .map_err(AppError::query)?
        .ok_or(AppError::NotFound("笔记不存在或未公开"))?;
    let toc_html: String = row.get("toc_html");
    let sections = note_sections(&toc_html);
    Ok(PublicNote {
        id: row.get("id"),
        slug: row.get("slug"),
        version: row.get("revision"),
        kind: note_kind(&row),
        title: row.get("title"),
        summary: row.get("summary"),
        content_html: row.get("content_html"),
        toc_html,
        tags: row.get("tags"),
        created_at: row.get("created_at"),
        updated_at: row.get("revision_at"),
        sections,
    })
}

fn validate(draft: &mut NoteDraft) -> Result<(), AppError> {
    draft.title = draft.title.trim().to_string();
    if draft.title.chars().count() > 200 || draft.content_md.len() > 200_000 {
        return Err(AppError::BadRequest(
            "标题最多 200 字，正文最多 200 KB".into(),
        ));
    }
    draft.tags = crate::api::posts::helpers::clean_tags(&draft.tags);
    if draft.tags.len() > 16 || draft.tags.iter().any(|t| t.chars().count() > 40) {
        return Err(AppError::BadRequest(
            "最多 16 个标签，每个标签最多 40 字".into(),
        ));
    }
    draft.notebook_ids.sort_unstable();
    draft.notebook_ids.dedup();
    if draft.notebook_ids.len() > MAX_NOTEBOOKS_PER_NOTE {
        return Err(AppError::BadRequest("最多收录到 30 个笔记本".into()));
    }
    if draft.id.is_some() && draft.expected_version.is_none() {
        return Err(AppError::BadRequest("更新笔记必须提供当前版本".into()));
    }
    Ok(())
}

pub async fn save(
    owner_id: i32,
    draft: NoteDraft,
    allowed_books: Option<&[i32]>,
) -> Result<Note, AppError> {
    save_with_notebooks(owner_id, draft, allowed_books, None).await
}

pub(crate) async fn save_with_notebooks(
    owner_id: i32,
    mut draft: NoteDraft,
    allowed_books: Option<&[i32]>,
    before_notebooks: Option<Vec<i32>>,
) -> Result<Note, AppError> {
    validate(&mut draft)?;
    if let Some(allowed) = allowed_books {
        if draft.notebook_ids.is_empty() || draft.notebook_ids.iter().any(|b| !allowed.contains(b))
        {
            return Err(AppError::Forbidden("笔记必须位于令牌授权的笔记本中"));
        }
    }
    let fields =
        crate::api::posts::helpers::render_post_fields(&draft.content_md, "draft", None).await?;
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;
    let (id, version) = if let Some(id) = draft.id {
        let row = tx.query_opt("SELECT version FROM notes WHERE id=$1 AND owner_id=$2 AND deleted_at IS NULL FOR UPDATE", &[&id, &owner_id]).await.map_err(AppError::query)?.ok_or(AppError::NotFound("笔记不存在或已移入回收站"))?;
        let current: i32 = row.get(0);
        if Some(current) != draft.expected_version {
            return Err(AppError::BadRequest(
                "笔记已在别处修改，请重新加载后再保存；当前编辑内容仍保留在页面".into(),
            ));
        }
        assert_note_in_books(&tx, id, allowed_books).await?;
        (id, current + 1)
    } else {
        let slug = uuid::Uuid::new_v4().simple().to_string();
        let id = tx
            .query_one(
                "INSERT INTO notes(owner_id, slug) VALUES ($1,$2) RETURNING id",
                &[&owner_id, &slug],
            )
            .await
            .map_err(AppError::tx)?
            .get(0);
        (id, 1)
    };
    let existing: Vec<i32> = if draft.id.is_some() {
        tx.query(
            "SELECT notebook_id FROM notebook_notes WHERE note_id=$1",
            &[&id],
        )
        .await
        .map_err(AppError::query)?
        .iter()
        .map(|r| r.get(0))
        .collect()
    } else {
        Vec::new()
    };
    if let Some(before) = before_notebooks.filter(|_| draft.id.is_some()) {
        if before.len() > MAX_NOTEBOOKS_PER_NOTE {
            return Err(AppError::BadRequest("最多收录到 30 个笔记本".into()));
        }
        let mut current = existing.clone();
        merge_notebook_ids(&mut current, &before, &draft.notebook_ids);
        if current.len() > MAX_NOTEBOOKS_PER_NOTE {
            return Err(AppError::BadRequest("最多收录到 30 个笔记本".into()));
        }
        draft.notebook_ids = current;
    }
    if let Some(allowed) = allowed_books {
        // 令牌只能增删授权范围内的笔记本；未被授权的已有归属会保留，合并总数不得超过上限。
        let retained_outside = existing.iter().filter(|id| !allowed.contains(id)).count();
        if retained_outside + draft.notebook_ids.len() > MAX_NOTEBOOKS_PER_NOTE {
            return Err(AppError::BadRequest("最多收录到 30 个笔记本".into()));
        }
    }
    // 先锁笔记，再按升序统一锁定所有新增、保留与将被移出的笔记本，消除并发编排锁序冲突。
    let mut lock_book_ids = draft.notebook_ids.clone();
    for &book_id in &existing {
        if allowed_books.is_none_or(|allowed| allowed.contains(&book_id)) {
            lock_book_ids.push(book_id);
        }
    }
    lock_book_ids.sort_unstable();
    lock_book_ids.dedup();
    let books = if lock_book_ids.is_empty() {
        Vec::new()
    } else {
        tx.query(
            "SELECT id, archived_at IS NOT NULL AS archived FROM notebooks \
             WHERE owner_id=$1 AND id=ANY($2) ORDER BY id FOR NO KEY UPDATE",
            &[&owner_id, &lock_book_ids],
        )
        .await
        .map_err(AppError::query)?
    };
    let mut owned_books = std::collections::HashMap::with_capacity(books.len());
    for row in &books {
        owned_books.insert(row.get::<_, i32>("id"), row.get::<_, bool>("archived"));
    }
    if draft
        .notebook_ids
        .iter()
        .any(|book_id| !owned_books.contains_key(book_id))
    {
        return Err(AppError::Forbidden("笔记本不存在或无权访问"));
    }
    if draft
        .notebook_ids
        .iter()
        .any(|book_id| owned_books.get(book_id) == Some(&true) && !existing.contains(book_id))
    {
        return Err(AppError::BadRequest("已归档的笔记本不能加入新笔记".into()));
    }
    tx.execute("INSERT INTO note_revisions(note_id, version, kind, title, content_md, content_html, toc_html, summary, tags) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        &[&id, &version, &draft.kind.as_str(), &draft.title, &draft.content_md, &fields.content_html, &fields.toc_html.unwrap_or_default(), &fields.auto_summary, &draft.tags]).await.map_err(AppError::tx)?;
    tx.execute(
        "UPDATE notes SET version=$2, updated_at=NOW() WHERE id=$1",
        &[&id, &version],
    )
    .await
    .map_err(AppError::tx)?;
    let allowed = allowed_books.map(|b| b.to_vec());
    tx.execute("DELETE FROM notebook_notes WHERE note_id=$1 AND NOT(notebook_id=ANY($2)) AND ($3::int[] IS NULL OR notebook_id=ANY($3))", &[&id, &draft.notebook_ids, &allowed]).await.map_err(AppError::tx)?;
    for book in &draft.notebook_ids {
        tx.execute("INSERT INTO notebook_notes(notebook_id, note_id, position) SELECT $1,$2,COALESCE(MAX(position),-1)+1 FROM notebook_notes WHERE notebook_id=$1 ON CONFLICT DO NOTHING", &[book, &id]).await.map_err(AppError::tx)?;
    }
    super::attachments::sync_refs(&tx, owner_id, id, version, &fields.content_html).await?;
    tx.commit().await.map_err(AppError::tx)?;
    // 笔记本归属变更可能立即影响已发布笔记在公开笔记本页的展示，同步失效缓存。
    crate::tasks::cache_sync::sync_after_write(&client).await;
    query_note(
        &client,
        Access::Owner(owner_id),
        Some(id),
        None,
        None,
        COLUMNS,
    )
    .await
}

pub async fn act(
    owner_id: i32,
    id: i32,
    expected: i32,
    action: NoteAction,
    allowed_books: Option<&[i32]>,
) -> Result<Note, AppError> {
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;
    act_in_transaction(&tx, owner_id, id, expected, action, allowed_books).await?;
    tx.commit().await.map_err(AppError::tx)?;
    crate::tasks::cache_sync::sync_after_write(&client).await;
    query_note(
        &client,
        Access::Owner(owner_id),
        Some(id),
        None,
        None,
        COLUMNS,
    )
    .await
}

pub async fn batch_act(
    owner_id: i32,
    mut targets: Vec<NoteBatchTarget>,
    action: NoteAction,
) -> Result<(), AppError> {
    if !matches!(
        action,
        NoteAction::Publish
            | NoteAction::Unpublish
            | NoteAction::IncludeKnowledge
            | NoteAction::ExcludeKnowledge
    ) {
        return Err(AppError::BadRequest("不支持此批量操作".into()));
    }
    if targets.is_empty() || targets.len() > MAX_NOTE_BATCH_SIZE {
        return Err(AppError::BadRequest("每次请选择 1 至 100 篇笔记".into()));
    }
    targets.sort_unstable_by_key(|target| target.id);
    if targets.windows(2).any(|pair| pair[0].id == pair[1].id) {
        return Err(AppError::BadRequest("不能重复选择同一篇笔记".into()));
    }
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;
    // 所有批量请求按 ID 递增锁行；校验或更新失败时由事务整体回滚。
    for target in targets {
        act_in_transaction(
            &tx,
            owner_id,
            target.id,
            target.expected_version,
            action,
            None,
        )
        .await?;
    }
    tx.commit().await.map_err(AppError::tx)?;
    crate::tasks::cache_sync::sync_after_write(&client).await;
    Ok(())
}

async fn assert_note_in_books(
    tx: &deadpool_postgres::Transaction<'_>,
    id: i32,
    allowed_books: Option<&[i32]>,
) -> Result<(), AppError> {
    let Some(allowed) = allowed_books else {
        return Ok(());
    };
    let found: bool = tx
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM notebook_notes WHERE note_id=$1 AND notebook_id=ANY($2))",
            &[&id, &allowed],
        )
        .await
        .map_err(AppError::query)?
        .get(0);
    if !found {
        return Err(AppError::Forbidden("笔记不在令牌授权范围内"));
    }
    Ok(())
}

async fn act_in_transaction(
    tx: &deadpool_postgres::Transaction<'_>,
    owner_id: i32,
    id: i32,
    expected: i32,
    action: NoteAction,
    allowed_books: Option<&[i32]>,
) -> Result<(), AppError> {
    let row = tx.query_opt("SELECT n.version, n.deleted_at, r.kind, r.title, r.content_md FROM notes n JOIN note_revisions r ON r.note_id=n.id AND r.version=n.version WHERE n.id=$1 AND n.owner_id=$2 FOR UPDATE OF n", &[&id, &owner_id]).await.map_err(AppError::query)?.ok_or(AppError::NotFound("笔记不存在"))?;
    // 与保存入口一样，先锁住笔记再检查归属，避免并发移动笔记绕过令牌范围。
    assert_note_in_books(tx, id, allowed_books).await?;
    if row.get::<_, i32>("version") != expected {
        return Err(AppError::BadRequest("笔记版本已变化，请重新加载".into()));
    }
    if row
        .get::<_, Option<chrono::DateTime<chrono::Utc>>>("deleted_at")
        .is_some()
        && action != NoteAction::Restore
    {
        return Err(AppError::BadRequest("请先从回收站恢复笔记".into()));
    }
    if matches!(action, NoteAction::Publish | NoteAction::IncludeKnowledge)
        && (row.get::<_, String>("content_md").trim().is_empty()
            || (note_kind(&row) == NoteKind::Topic
                && row.get::<_, String>("title").trim().is_empty()))
    {
        return Err(AppError::BadRequest(
            "请先填写正文；主题笔记还需要标题".into(),
        ));
    }
    let update = match action {
        NoteAction::Publish => {
            "published_version=version, published_at=COALESCE(published_at,NOW())"
        }
        NoteAction::Unpublish => "published_version=NULL, published_at=NULL",
        NoteAction::IncludeKnowledge => "knowledge_version=version",
        NoteAction::ExcludeKnowledge => "knowledge_version=NULL",
        NoteAction::Trash => {
            "deleted_at=NOW(), published_version=NULL, published_at=NULL, knowledge_version=NULL"
        }
        NoteAction::Restore => "deleted_at=NULL",
    };
    tx.execute(
        &format!("UPDATE notes SET {update}, updated_at=NOW() WHERE id=$1"),
        &[&id],
    )
    .await
    .map_err(AppError::tx)?;
    Ok(())
}

pub async fn history(owner_id: i32, id: i32) -> Result<Vec<NoteRevision>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let rows = client.query("SELECT r.version,r.title,r.created_at FROM note_revisions r JOIN notes n ON n.id=r.note_id WHERE n.id=$1 AND n.owner_id=$2 ORDER BY r.version DESC LIMIT 100", &[&id, &owner_id]).await.map_err(AppError::query)?;
    Ok(rows
        .iter()
        .map(|r| NoteRevision {
            version: r.get(0),
            title: r.get(1),
            created_at: r.get(2),
        })
        .collect())
}

pub async fn notebooks(access: Access) -> Result<Vec<Notebook>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    query_notebooks(&client, access, None).await
}

pub(crate) async fn owner_notebook(owner: i32, id: i32) -> Result<Option<Notebook>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    Ok(query_notebooks(&client, Access::Owner(owner), Some(id))
        .await?
        .into_iter()
        .next())
}

async fn query_notebooks(
    client: &tokio_postgres::Client,
    access: Access,
    id: Option<i32>,
) -> Result<Vec<Notebook>, AppError> {
    let owner = access.owner();
    let books = access.books();
    let include_archived = matches!(access, Access::Owner(_));
    let sql = format!("SELECT b.*, (SELECT COUNT(*) FROM notebook_notes bn JOIN notes n ON n.id=bn.note_id WHERE bn.notebook_id=b.id AND n.deleted_at IS NULL AND n.{} IS NOT NULL) AS note_count
        FROM notebooks b WHERE ($1::int IS NULL AND b.is_public OR b.owner_id=$1)
        AND ($2::int[] IS NULL OR b.id=ANY($2)) AND ($3 OR b.archived_at IS NULL)
        AND ($4::int IS NULL OR b.id=$4)
        ORDER BY b.updated_at DESC,b.id DESC", access.revision());
    let rows = client
        .query(&sql, &[&owner, &books, &include_archived, &id])
        .await
        .map_err(AppError::query)?;
    Ok(rows
        .iter()
        .map(|r| Notebook {
            id: r.get("id"),
            title: r.get("title"),
            description: r.get("description"),
            is_public: r.get("is_public"),
            archived_at: r.get("archived_at"),
            note_count: r.get("note_count"),
            updated_at: r.get("updated_at"),
        })
        .collect())
}

pub async fn save_notebook(owner_id: i32, input: NotebookInput) -> Result<(), AppError> {
    let title = input.title.trim();
    if title.is_empty()
        || title.chars().count() > MAX_NOTEBOOK_TITLE_LENGTH
        || input.description.chars().count() > 1000
    {
        return Err(AppError::BadRequest(format!(
            "笔记本标题为 1–{MAX_NOTEBOOK_TITLE_LENGTH} 字，介绍最多 1000 字"
        )));
    }
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    if let Some(id) = input.id {
        let tx = client.transaction().await.map_err(AppError::tx)?;
        let changed = tx
            .execute(
                "UPDATE notebooks SET title=$3,description=$4,is_public=$5,updated_at=NOW() \
                 WHERE id=$1 AND owner_id=$2 AND (archived_at IS NULL OR NOT $5)",
                &[&id, &owner_id, &title, &input.description, &input.is_public],
            )
            .await
            .map_err(AppError::tx)?;
        if changed == 0 {
            return Err(AppError::BadRequest(
                "笔记本不存在，或已归档；请先恢复再公开".into(),
            ));
        }
        if let Some(ids) = input.note_ids.as_deref() {
            reorder_in_tx(&tx, id, ids).await?;
        }
        tx.commit().await.map_err(AppError::tx)?;
    } else {
        if input.note_ids.as_deref().is_some_and(|ids| !ids.is_empty()) {
            return Err(AppError::BadRequest(
                "新建笔记本不能同时指定目录排序".into(),
            ));
        }
        client
            .execute(
                "INSERT INTO notebooks(owner_id,title,description,is_public) VALUES ($1,$2,$3,$4)",
                &[&owner_id, &title, &input.description, &input.is_public],
            )
            .await
            .map_err(AppError::query)?;
    }
    crate::tasks::cache_sync::sync_after_write(&client).await;
    Ok(())
}

pub async fn add_notebook_notes(
    owner_id: i32,
    book: i32,
    ids: Vec<i32>,
) -> Result<NotebookAddResult, AppError> {
    if ids.is_empty() || ids.len() > MAX_NOTE_BATCH_SIZE {
        return Err(AppError::BadRequest(format!(
            "每次请选择 1 至 {MAX_NOTE_BATCH_SIZE} 篇笔记"
        )));
    }
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;
    let mut locked_ids = ids.clone();
    locked_ids.sort_unstable();
    locked_ids.dedup();
    let notes = tx
        .query(
            "SELECT id FROM notes WHERE owner_id=$1 AND id=ANY($2) AND deleted_at IS NULL
             ORDER BY id FOR NO KEY UPDATE",
            &[&owner_id, &locked_ids],
        )
        .await
        .map_err(AppError::query)?;
    if notes.len() != locked_ids.len() {
        return Err(AppError::BadRequest(
            "所选笔记中有笔记已移入回收站或不可访问".into(),
        ));
    }
    tx.query_opt(
        "SELECT id FROM notebooks WHERE id=$1 AND owner_id=$2 AND archived_at IS NULL FOR NO KEY UPDATE",
        &[&book, &owner_id],
    )
    .await
    .map_err(AppError::query)?
    .ok_or(AppError::NotFound("笔记本不存在或已归档"))?;
    let exceeds_limit: bool = tx.query_one(
        "SELECT EXISTS(
             SELECT 1 FROM unnest($1::int[]) AS selected(id)
             WHERE NOT EXISTS (SELECT 1 FROM notebook_notes WHERE note_id=selected.id AND notebook_id=$2)
             AND (SELECT COUNT(*) FROM notebook_notes WHERE note_id=selected.id) >= $3
         )",
        &[&locked_ids, &book, &(MAX_NOTEBOOKS_PER_NOTE as i64)],
    ).await.map_err(AppError::query)?.get(0);
    if exceeds_limit {
        return Err(AppError::BadRequest(
            "所选笔记中有笔记已达到 30 个笔记本的收录上限".into(),
        ));
    }
    let added = tx.execute(
        "WITH picks AS (
             SELECT id, min(ord) AS ord FROM unnest($2::int[]) WITH ORDINALITY AS selected(id, ord)
             WHERE NOT EXISTS (SELECT 1 FROM notebook_notes WHERE notebook_id=$1 AND note_id=selected.id)
             GROUP BY id
         ), tail AS (
             SELECT COALESCE(MAX(position), -1) AS position FROM notebook_notes WHERE notebook_id=$1
         )
         INSERT INTO notebook_notes(notebook_id, note_id, position)
         SELECT $1, picks.id, tail.position + row_number() OVER (ORDER BY picks.ord)
         FROM picks CROSS JOIN tail",
        &[&book, &ids],
    ).await.map_err(AppError::query)?;
    let entries = query_notebook_order(&tx, owner_id, book).await?;
    tx.commit().await.map_err(AppError::tx)?;
    crate::tasks::cache_sync::sync_after_write(&client).await;
    Ok(NotebookAddResult { added, entries })
}

pub async fn notebook_order(owner_id: i32, book: i32) -> Result<Vec<NotebookEntry>, AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    query_notebook_order(&client, owner_id, book).await
}

async fn query_notebook_order(
    client: &impl deadpool_postgres::GenericClient,
    owner_id: i32,
    book: i32,
) -> Result<Vec<NotebookEntry>, AppError> {
    let rows = client.query(
        "SELECT n.id, CASE WHEN r.title='' THEN r.summary ELSE r.title END,
         n.published_version IS NOT NULL, n.version > COALESCE(n.published_version, n.version), n.deleted_at IS NOT NULL
         FROM notebook_notes bn
         JOIN notebooks b ON b.id=bn.notebook_id JOIN notes n ON n.id=bn.note_id
         JOIN note_revisions r ON r.note_id=n.id AND r.version=n.version
         WHERE b.id=$1 AND b.owner_id=$2 ORDER BY bn.position,n.id",
        &[&book, &owner_id],
    ).await.map_err(AppError::query)?;
    Ok(rows
        .iter()
        .map(|r| NotebookEntry {
            id: r.get(0),
            title: r.get(1),
            published: r.get(2),
            ahead: r.get(3),
            trashed: r.get(4),
        })
        .collect())
}

pub async fn archive_notebook(owner_id: i32, id: i32, archived: bool) -> Result<(), AppError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;
    let changed = client.execute(
        "UPDATE notebooks SET archived_at=CASE WHEN $3 THEN COALESCE(archived_at,NOW()) ELSE NULL END,
         is_public=CASE WHEN $3 THEN FALSE ELSE is_public END, updated_at=NOW() WHERE id=$1 AND owner_id=$2",
        &[&id,&owner_id,&archived],
    ).await.map_err(AppError::query)?;
    if changed == 0 {
        return Err(AppError::NotFound("笔记本不存在"));
    }
    crate::tasks::cache_sync::sync_after_write(&client).await;
    Ok(())
}

/// 在已持有笔记本行锁的事务内按完整成员快照原子更新目录顺序。
async fn reorder_in_tx(
    tx: &deadpool_postgres::Transaction<'_>,
    book: i32,
    ids: &[i32],
) -> Result<(), AppError> {
    // 在 Rust 侧排序并判重，避免 SQL 层对大数组（4096/8192）重复执行排序。
    let mut sorted_ids = ids.to_vec();
    sorted_ids.sort_unstable();
    if sorted_ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(AppError::BadRequest(
            "笔记本内容已变化，请刷新后排序".into(),
        ));
    }
    let stmt = tx
        .prepare_cached(
            "WITH requested AS (
                 SELECT note_id, (ord - 1)::int AS position
                 FROM unnest($2::int[]) WITH ORDINALITY AS input(note_id, ord)
             ), membership AS (
                 SELECT ARRAY(SELECT note_id FROM notebook_notes WHERE notebook_id=$1 ORDER BY note_id)
                      = $3::int[] AS matches
             ), changed AS (
                 UPDATE notebook_notes bn SET position=r.position
                 FROM requested r
                 WHERE (SELECT matches FROM membership)
                   AND bn.notebook_id=$1 AND bn.note_id=r.note_id AND bn.position<>r.position
             )
             SELECT matches FROM membership",
        )
        .await
        .map_err(AppError::tx)?;
    let matches: bool = tx
        .query_one(&stmt, &[&book, &ids, &sorted_ids])
        .await
        .map_err(AppError::tx)?
        .get(0);
    if !matches {
        return Err(AppError::BadRequest(
            "笔记本内容已变化，请刷新后排序".into(),
        ));
    }
    Ok(())
}

pub async fn reorder(owner_id: i32, book: i32, ids: Vec<i32>) -> Result<(), AppError> {
    let mut client = get_conn().await.map_err(AppError::db_conn)?;
    let tx = client.transaction().await.map_err(AppError::tx)?;
    let lock_stmt = tx
        .prepare_cached("SELECT id FROM notebooks WHERE id=$1 AND owner_id=$2 FOR NO KEY UPDATE")
        .await
        .map_err(AppError::query)?;
    tx.query_opt(&lock_stmt, &[&book, &owner_id])
        .await
        .map_err(AppError::query)?
        .ok_or(AppError::NotFound("笔记本不存在"))?;
    reorder_in_tx(&tx, book, &ids).await?;
    tx.commit().await.map_err(AppError::tx)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    const TWO_USERS_SQL: &str = "TRUNCATE users CASCADE;
        INSERT INTO users(id,username,email,password_hash,role) VALUES
        (1,'note-owner','note@test.invalid','unused','admin'),
        (2,'note-other','other@test.invalid','unused','blocked');";

    fn draft_md(md: &str) -> NoteDraft {
        NoteDraft {
            content_md: md.into(),
            ..Default::default()
        }
    }

    fn topic_draft(title: &str, md: &str, notebook_ids: Vec<i32>) -> NoteDraft {
        NoteDraft {
            title: title.into(),
            kind: NoteKind::Topic,
            content_md: md.into(),
            notebook_ids,
            ..Default::default()
        }
    }

    async fn note_get(access: Access, id: i32) -> Result<Note, AppError> {
        get(access, Some(id), None, None).await
    }

    async fn owner_get(id: i32) -> Note {
        note_get(Access::Owner(1), id).await.unwrap()
    }

    async fn save_ok(owner: i32, draft: NoteDraft) -> Note {
        save(owner, draft, None).await.unwrap()
    }

    async fn act_ok(owner: i32, id: i32, version: i32, action: NoteAction) {
        act(owner, id, version, action, None).await.unwrap();
    }

    async fn batch_ok(targets: &[NoteBatchTarget], action: NoteAction) {
        batch_act(1, targets.to_vec(), action).await.unwrap();
    }

    async fn assert_versions(notes: &[Note], pub_v: Option<i32>, know_v: Option<i32>) {
        for note in notes {
            let cur = owner_get(note.id).await;
            assert_eq!(
                (cur.published_version, cur.knowledge_version),
                (pub_v, know_v)
            );
        }
    }

    async fn create_book(owner: i32, title: &str, is_public: bool) {
        let input = NotebookInput {
            title: title.into(),
            is_public,
            ..Default::default()
        };
        save_notebook(owner, input).await.unwrap();
    }

    async fn find_book(owner: i32, id: i32) -> Notebook {
        notebooks(Access::Owner(owner))
            .await
            .unwrap()
            .into_iter()
            .find(|b| b.id == id)
            .unwrap()
    }

    fn targets_rev(notes: &[Note]) -> Vec<NoteBatchTarget> {
        notes
            .iter()
            .rev()
            .map(|n| NoteBatchTarget {
                id: n.id,
                expected_version: n.version,
            })
            .collect()
    }

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_notes_test"]
    fn notes_database_batch_actions_are_atomic_and_revision_specific() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db("ygg_notes_test", TWO_USERS_SQL).await;
            drop(client);

            let mut notes = Vec::new();
            for title in ["批量甲", "批量乙"] {
                notes.push(save_ok(1, topic_draft(title, "初始工作稿", vec![])).await);
            }
            // 反序传入，存储层仍按 ID 递增锁行。
            batch_ok(&targets_rev(&notes), NoteAction::IncludeKnowledge).await;
            assert_versions(&notes, None, Some(1)).await;

            // 发布必须指向当前工作稿，且不能顺带推进知识库版本。
            for note in &mut notes {
                let mut draft = note.draft();
                draft.content_md = format!("{} 的最新工作稿", note.title);
                *note = save_ok(1, draft).await;
            }
            let targets = targets_rev(&notes);
            batch_ok(&targets, NoteAction::Publish).await;
            assert_versions(&notes, Some(2), Some(1)).await;
            for note in &notes {
                let public = note_get(Access::Public, note.id).await.unwrap();
                assert_eq!(
                    (public.version, public.content_md),
                    (2, note.content_md.clone())
                );
            }

            batch_ok(&targets, NoteAction::ExcludeKnowledge).await;
            assert_versions(&notes, Some(2), None).await;
            batch_ok(&targets, NoteAction::IncludeKnowledge).await;
            batch_ok(&targets, NoteAction::Unpublish).await;
            for note in &notes {
                let cur = owner_get(note.id).await;
                assert_eq!(
                    (
                        cur.published_version,
                        cur.published_at,
                        cur.knowledge_version
                    ),
                    (None, None, Some(2))
                );
            }

            // 失败目标 ID 更大，确保此前已更新的第一条也会回滚（含时间戳）。
            let foreign = save_ok(2, draft_md("他人的笔记")).await;
            let trashed = save_ok(1, draft_md("回收站笔记")).await;
            act_ok(1, trashed.id, 1, NoteAction::Trash).await;
            let empty = save_ok(1, NoteDraft::default()).await;
            let untitled = save_ok(1, topic_draft("", "没有标题的主题", vec![])).await;
            let v1 = |id| NoteBatchTarget {
                id,
                expected_version: 1,
            };
            let invalid = [
                notes[1].id,
                foreign.id,
                trashed.id,
                empty.id,
                untitled.id,
                i32::MAX,
            ]
            .map(v1);
            for (action, slice) in [
                (NoteAction::Publish, &invalid[..]),
                (NoteAction::IncludeKnowledge, &invalid[..]),
                (NoteAction::Unpublish, &invalid[..3]),
                (NoteAction::ExcludeKnowledge, &invalid[..3]),
            ] {
                for &target in slice {
                    let before = owner_get(notes[0].id).await;
                    assert!(
                        batch_act(1, vec![targets[1], target], action)
                            .await
                            .is_err(),
                        "invalid target must abort the entire batch: {target:?}, {action:?}"
                    );
                    assert_eq!(
                        owner_get(notes[0].id).await,
                        before,
                        "no partial state or timestamp writes"
                    );
                }
            }
            for action in [NoteAction::Trash, NoteAction::Restore] {
                assert!(batch_act(1, targets.clone(), action).await.is_err());
            }
            for bad in [Vec::new(), vec![targets[0]; 101], vec![targets[0]; 2]] {
                assert!(batch_act(1, bad, NoteAction::Publish).await.is_err());
            }
            for note in &notes {
                assert!(owner_get(note.id).await.deleted_at.is_none());
            }
        });
    }

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_notes_test"]
    fn notes_database_workflow() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db("ygg_notes_test", TWO_USERS_SQL).await;
            create_book(1, "公开主题", true).await;
            create_book(1, "私密主题", false).await;
            let books = notebooks(Access::Owner(1)).await.unwrap();
            let public = books.iter().find(|b| b.is_public).unwrap().id;
            let private = books.iter().find(|b| !b.is_public).unwrap().id;

            let mut d = topic_draft("所有权", "第一版 Rust 100%_", vec![public, private]);
            d.tags = vec![r"数据_100%\rust".into(), "跨界甲".into(), "跨界乙".into()];
            let note = save_ok(1, d).await;
            assert!(note_get(Access::Public, note.id).await.is_err());
            assert!(note_get(Access::Owner(2), note.id).await.is_err());
            assert_eq!(list(Access::Public, NoteFilter::default()).await.unwrap().total, 0);
            assert_eq!(notebooks(Access::Public).await.unwrap()[0].note_count, 0);

            act_ok(1, note.id, 1, NoteAction::Publish).await;
            act_ok(1, note.id, 1, NoteAction::IncludeKnowledge).await;
            let mut draft = note.draft();
            draft.content_md = "第二版，尚未发布".into();
            draft.tags = vec!["工作稿标签".into()];
            assert_eq!(save_ok(1, draft.clone()).await.version, 2);
            assert!(save(1, draft, None).await.is_err(), "stale writes must fail");

            let published = get(Access::Public, Some(note.id), None, Some(2)).await.unwrap();
            assert_eq!(published.version, 1, "public cannot select a draft revision");
            assert_eq!(published.notebook_ids, vec![public]);
            assert!(published.knowledge_version.is_none());

            // 公开详情 DTO 与 get(Access::Public) 一致，且不携带编辑 Markdown 与内部字段。
            let public_note = get_public(&note.slug).await.unwrap();
            assert_eq!(public_note.version, 1, "公开详情固定为已发布版本");
            assert_eq!(public_note.content_html, published.content_html);
            assert_eq!(public_note.updated_at, published.updated_at);
            let payload = serde_json::to_value(&public_note).unwrap();
            for key in ["content_md", "knowledge_version", "notebook_ids"] {
                assert!(payload.get(key).is_none(), "{key}");
            }
            assert!(get_public("绝不存在的别名").await.is_err());

            let knowledge = Access::Knowledge { owner_id: 1, notebook_ids: Some(vec![private]) };
            assert_eq!(note_get(knowledge.clone(), note.id).await.unwrap().version, 1);
            let empty_k = Access::Knowledge { owner_id: 1, notebook_ids: Some(vec![]) };
            assert!(note_get(empty_k, note.id).await.is_err());

            for (access, query, notebook_id, expected) in [
                (Access::Public, "100%_", None, 1),
                (Access::Public, r"_100%\RUST", None, 1),
                (knowledge.clone(), r"_100%\RUST", None, 1),
                (Access::Owner(1), r"_100%\RUST", None, 0),
                (Access::Owner(1), "工作稿标签", None, 1),
                (Access::Public, "跨界甲\n跨界乙", None, 0),
                (Access::Public, "第二版", None, 0),
                (Access::Public, "", Some(private), 0),
            ] {
                let filter = NoteFilter { query: query.into(), notebook_id, ..Default::default() };
                let res = list(access, filter).await.unwrap();
                assert_eq!((res.total, res.notes.len() as i64), (expected, expected), "{query}");
            }

            act_ok(1, note.id, 2, NoteAction::Unpublish).await;
            assert!(note_get(Access::Public, note.id).await.is_err());
            assert!(get_public(&note.slug).await.is_err());
            assert!(note_get(knowledge.clone(), note.id).await.is_ok());

            act_ok(1, note.id, 2, NoteAction::Trash).await;
            assert!(note_get(knowledge, note.id).await.is_err());
            let trash_filter = NoteFilter { trash: true, ..Default::default() };
            assert_eq!(list(Access::Owner(1), trash_filter).await.unwrap().total, 1);

            act_ok(1, note.id, 2, NoteAction::Restore).await;
            assert!(note_get(Access::Public, note.id).await.is_err(), "restore never republishes");
            assert_eq!(history(1, note.id).await.unwrap().len(), 2);
            let mut old = get(Access::Owner(1), Some(note.id), None, Some(1)).await.unwrap().draft();
            old.expected_version = Some(2);
            assert_eq!(save_ok(1, old).await.version, 3, "restoration creates a new version");
            assert!(act(2, note.id, 3, NoteAction::Publish, None).await.is_err());
            reorder(1, public, vec![note.id]).await.unwrap();
            assert!(reorder(2, public, vec![note.id]).await.is_err());

            // 私密图片不能靠猜 URL 读取；发布和撤回立即改变访问权。
            let image_id = uuid::Uuid::new_v4();
            client
                .execute(
                    "INSERT INTO note_attachments(id,owner_id,mime,data) VALUES($1,1,'image/png',$2)",
                    &[&image_id, &vec![1u8, 2, 3]],
                )
                .await
                .unwrap();
            let read_media = || {
                crate::api::notes::attachments::read(
                    axum::http::HeaderMap::new(),
                    axum::extract::Path(image_id.to_string()),
                )
            };
            assert_eq!(read_media().await.status(), StatusCode::NOT_FOUND);
            let ref_md = format!(
                "`/note-media/{image_id}`\n\n![外站](https://example.invalid/note-media/{image_id})"
            );
            let ref_only = save_ok(1, draft_md(&ref_md)).await;
            act_ok(1, ref_only.id, 1, NoteAction::Publish).await;
            assert_eq!(
                read_media().await.status(),
                StatusCode::NOT_FOUND,
                "code examples and remote URLs cannot publish local media"
            );
            let img_draft = draft_md(&format!("![私密图片](/note-media/{image_id})"));
            assert!(save(2, img_draft.clone(), None).await.is_err(), "cannot reuse someone else's private attachment");
            let img_note = save_ok(1, img_draft).await;
            act_ok(1, img_note.id, 1, NoteAction::IncludeKnowledge).await;
            assert_eq!(
                read_media().await.status(),
                StatusCode::NOT_FOUND,
                "knowledge enrollment is not public access"
            );
            act_ok(1, img_note.id, 1, NoteAction::Publish).await;
            let resp = read_media().await;
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(resp.headers()["cache-control"], "private, no-store");
            let mut next = img_note.draft();
            next.content_md = "草稿移除了图片，公开版仍保留".into();
            save_ok(1, next).await;
            assert_eq!(read_media().await.status(), StatusCode::OK);
            act_ok(1, img_note.id, 2, NoteAction::Unpublish).await;
            assert_eq!(read_media().await.status(), StatusCode::NOT_FOUND);

            // 公开素材即使只被笔记历史版引用，也不能变成可清理孤儿。
            let asset_id = uuid::Uuid::new_v4();
            let path = format!("2026/09/20/{asset_id}.webp");
            client
                .execute(
                    "INSERT INTO assets(id,path,filename,mime,size_bytes,width,height) VALUES($1,$2,$3,'image/webp',3,1,1)",
                    &[&asset_id, &path, &asset_id.to_string()],
                )
                .await
                .unwrap();
            let asset_note = save_ok(1, draft_md(&format!("![素材](/uploads/{path})"))).await;
            let mut next = asset_note.draft();
            next.content_md = "新草稿不再使用图片".into();
            save_ok(1, next).await;
            act_ok(1, asset_note.id, 2, NoteAction::Trash).await;
            let assets = crate::api::assets::list::list_assets_impl(
                crate::models::asset::AssetFilter::Used,
                asset_id.to_string(),
                crate::models::asset::AssetSort::CreatedDesc,
                1,
            )
            .await
            .unwrap();
            assert_eq!((assets.total, assets.assets[0].ref_count), (1, 1));
            assert!(matches!(
                &assets.assets[0].refs[0],
                crate::models::asset::AssetRef::Note { note_id, .. } if *note_id == asset_note.id
            ));
            assert!(
                !crate::api::assets::delete::delete_asset_impl(asset_id.to_string())
                    .await
                    .unwrap()
                    .success
            );

            // 状态筛选与笔记本归档/恢复行为。
            let filtered = save_ok(
                1,
                NoteDraft {
                    title: "状态筛选验收".into(),
                    content_md: "正文".into(),
                    notebook_ids: vec![public],
                    ..Default::default()
                },
            )
            .await;
            let count = |scope, published, knowledge| async move {
                let f = NoteFilter { query: "状态筛选验收".into(), published, knowledge, ..Default::default() };
                list(scope, f).await.unwrap().total
            };
            assert_eq!(count(Access::Owner(1), Some(false), Some(false)).await, 1);
            assert_eq!(count(Access::Owner(1), Some(true), None).await, 0);
            act_ok(1, filtered.id, 1, NoteAction::Publish).await;
            assert_eq!(count(Access::Owner(1), Some(true), Some(false)).await, 1);
            act_ok(1, filtered.id, 1, NoteAction::IncludeKnowledge).await;
            assert_eq!(count(Access::Owner(1), Some(true), Some(true)).await, 1);
            assert_eq!(count(Access::Owner(1), None, Some(false)).await, 0);
            assert_eq!(
                count(Access::Public, Some(false), Some(false)).await,
                1,
                "public endpoint ignores private state probes"
            );

            assert!(archive_notebook(2, public, true).await.is_err());
            let entries = list_notebook_entries(public, 1).await.unwrap();
            let past_end = list_notebook_entries(public, 100_000).await.unwrap();
            assert!(entries.total > 0);
            assert_eq!(past_end.total, entries.total);
            assert!(past_end.notes.is_empty());
            archive_notebook(1, public, true).await.unwrap();
            assert_eq!(list_notebook_entries(public, 1).await.unwrap().total, 0);
            assert!(notebooks(Access::Public).await.unwrap().iter().all(|b| b.id != public));
            let archived = find_book(1, public).await;
            assert!(archived.archived_at.is_some() && !archived.is_public);
            assert!(note_get(Access::Public, filtered.id).await.is_ok(), "archiving directory does not retract published notes");
            let knowledge = Access::Knowledge { owner_id: 1, notebook_ids: Some(vec![public]) };
            assert!(note_get(knowledge.clone(), filtered.id).await.is_ok(), "archiving does not silently revoke grants");
            assert!(notebooks(knowledge).await.unwrap().is_empty());
            let repub_book = NotebookInput {
                id: Some(public),
                title: "归档目录".into(),
                is_public: true,
                ..Default::default()
            };
            assert!(save_notebook(1, repub_book).await.is_err());
            // 已归档笔记本禁止通过存稿接口新加笔记，但既有成员仍可继续编辑。
            let mut into_archived = draft_md("误入归档");
            into_archived.notebook_ids = vec![public];
            assert!(save(1, into_archived, None).await.is_err());
            let outsider = save_ok(1, draft_md("本外笔记")).await;
            let mut join_archived = outsider.draft();
            join_archived.notebook_ids = vec![public];
            assert!(save(1, join_archived, None).await.is_err());
            let mut keep_archived = filtered.draft();
            keep_archived.content_md = "归档内继续编辑".into();
            let edited_existing = save_ok(1, keep_archived).await;
            assert_eq!(edited_existing.notebook_ids, vec![public]);
            archive_notebook(1, public, false).await.unwrap();
            let restored = find_book(1, public).await;
            assert!(restored.archived_at.is_none());
            assert!(!restored.is_public, "restore requires explicit re-publication");
            assert_eq!(owner_get(filtered.id).await.notebook_ids, vec![public]);
        });
    }

    #[test]
    #[ignore = "requires disposable DATABASE_URL database ygg_notes_test"]
    fn notes_database_context_workflow() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(async {
            let (_guard, client) = crate::db::fresh_db("ygg_notes_test", TWO_USERS_SQL).await;
            for title in ["甲", "乙", "丙"] {
                create_book(1, title, true).await;
            }
            let books = notebooks(Access::Owner(1)).await.unwrap();
            let book = |title: &str| books.iter().find(|b| b.title == title).unwrap().id;
            let (a, b, c) = (book("甲"), book("乙"), book("丙"));

            let mut ids = Vec::new();
            for (title, notebook_ids, publish) in [
                ("第一篇", vec![a, b], true),
                ("草稿", vec![a], false),
                ("第二篇", vec![a, c], true),
                ("第三篇", vec![a], true),
            ] {
                let note = save_ok(
                    1,
                    topic_draft(title, &format!("## 小节\n\n{title}"), notebook_ids),
                )
                .await;
                if publish {
                    act_ok(1, note.id, 1, NoteAction::Publish).await;
                }
                ids.push(note);
            }
            reorder(1, a, ids.iter().map(|n| n.id).collect())
                .await
                .unwrap();
            archive_notebook(1, c, true).await.unwrap();
            let slug = |i: usize| ids[i].slug.clone();

            // 属于两个公开笔记本又没指明时不猜；指明后用它。
            assert!(context(&slug(0), None).await.unwrap().is_none());
            let first = context(&slug(0), Some(a)).await.unwrap().unwrap();
            assert_eq!(first.notebook.id, a);
            let titles: Vec<_> = first.siblings.iter().map(|s| s.title.as_str()).collect();
            assert_eq!(
                titles,
                ["第一篇", "第二篇", "第三篇"],
                "unpublished siblings are excluded"
            );
            assert_eq!((first.position, first.total), (1, 3));
            assert!(first.prev.is_none());
            assert_eq!(first.next.as_ref().unwrap().slug, slug(2));
            // 已归档的笔记本被忽略，只剩一个公开候选时用它。
            assert_eq!(
                context(&slug(2), Some(c))
                    .await
                    .unwrap()
                    .unwrap()
                    .notebook
                    .id,
                a
            );
            let last = context(&slug(3), None).await.unwrap().unwrap();
            assert_eq!(last.position, 3);
            assert!(last.next.is_none());
            assert_eq!(last.prev.as_ref().unwrap().slug, slug(2));
            // 未发布的笔记没有上下文。
            assert!(context(&slug(1), Some(a)).await.unwrap().is_none());

            let listed = list(Access::Public, NoteFilter::default()).await.unwrap();
            assert!(listed
                .notes
                .iter()
                .all(|n| n.sections == 1 && n.toc_html.is_empty()));
            let s = stats(8).await.unwrap();
            assert_eq!((s.moments, s.topics), (0, 3));

            // 旧笔记本的位置可有空档；换序仍须写入从零开始的连续位置。
            client.execute(
                "UPDATE notebook_notes SET position=position*2+10 WHERE notebook_id=$1",
                &[&a],
            ).await.unwrap();
            let mut order: Vec<_> = ids.iter().map(|n| n.id).collect();
            order.swap(0, 2);
            assert!(matches!(reorder(2, a, order.clone()).await, Err(AppError::NotFound(_))));
            reorder(1, a, order.clone()).await.unwrap();
            let mut duplicate = order.clone();
            duplicate[0] = duplicate[2];
            assert!(matches!(reorder(1, a, duplicate).await, Err(AppError::BadRequest(_))));
            assert!(matches!(reorder(1, a, vec![]).await, Err(AppError::BadRequest(_))));
            let saved: Vec<(i32, i32)> = client.query(
                "SELECT note_id, position FROM notebook_notes WHERE notebook_id=$1 ORDER BY position",
                &[&a],
            ).await.unwrap().iter().map(|r| (r.get(0), r.get(1))).collect();
            assert_eq!(saved, order.iter().enumerate().map(|(i, &id)| (id, i as i32)).collect::<Vec<_>>());
            let new_first = context(&slug(2), Some(a)).await.unwrap().unwrap();
            assert_eq!(new_first.position, 1);
            assert_eq!(new_first.next.as_ref().unwrap().slug, slug(0));

            // 资料与目录排序联合保存：目录校验失败时资料修改必须一并回滚，不留半提交状态。
            let before_book = find_book(1, a).await;
            let stale_order = order[..order.len() - 1].to_vec();
            assert!(matches!(
                save_notebook(
                    1,
                    NotebookInput {
                        id: Some(a),
                        title: "不应落库的标题".into(),
                        description: "不应落库的简介".into(),
                        is_public: false,
                        note_ids: Some(stale_order),
                    },
                )
                .await,
                Err(AppError::BadRequest(_))
            ));
            let after_abort = find_book(1, a).await;
            assert_eq!(after_abort.title, before_book.title);
            assert_eq!(after_abort.is_public, before_book.is_public);

            // 提供完整成员列表时，资料与新顺序在同一事务内原子生效。
            let mut reversed = order.clone();
            reversed.reverse();
            save_notebook(
                1,
                NotebookInput {
                    id: Some(a),
                    title: "原子更新标题".into(),
                    description: "原子更新简介".into(),
                    is_public: true,
                    note_ids: Some(reversed.clone()),
                },
            )
            .await
            .unwrap();
            let after_commit = find_book(1, a).await;
            assert_eq!(after_commit.title, "原子更新标题");
            let saved_order: Vec<i32> = client
                .query(
                    "SELECT note_id FROM notebook_notes WHERE notebook_id=$1 ORDER BY position",
                    &[&a],
                )
                .await
                .unwrap()
                .iter()
                .map(|r| r.get(0))
                .collect();
            assert_eq!(saved_order, reversed);
        });
    }
}
