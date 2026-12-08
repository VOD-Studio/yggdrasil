//! 固定大小的公开归档分页，与首页列表的 50 条上限独立。
use crate::api::error::ApiError;
#[cfg(not(feature = "server"))]
use leptos::prelude::*;

use crate::models::archive::ArchivePost;

pub const ARCHIVE_PAGE_SIZE: usize = 100;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ArchiveResponse {
    pub posts: Vec<ArchivePost>,
    pub total: i64,
}

#[cfg_attr(not(feature = "server"), server(ListArchivePosts, endpoint = "list_archive_posts", input = leptos::server_fn::codec::Json))]
pub async fn list_archive_posts(page: i32) -> Result<ArchiveResponse, ApiError> {
    use crate::api::error::AppError;
    let page = page.clamp(1, 10_000);
    let (cache_gen, cached) = crate::cache::get_archive(page).await;
    if let Some(response) = cached {
        return Ok(response);
    }
    let client = crate::db::pool::get_conn()
        .await
        .map_err(AppError::db_conn)?;
    let rows = client
        .query(
            "WITH totals AS (
                 SELECT COUNT(*) AS total FROM posts
                 WHERE status = 'published' AND deleted_at IS NULL
             ), page AS (
                 SELECT id, title, slug, COALESCE(published_at, created_at) AS published_at, reading_time
                 FROM posts
                 WHERE status = 'published' AND deleted_at IS NULL
                 ORDER BY COALESCE(published_at, created_at) DESC, id DESC
                 LIMIT $1 OFFSET $2
             )
             SELECT totals.total, p.id, p.title, p.slug, p.published_at, p.reading_time,
                    CASE WHEN p.id IS NULL THEN '{}'::text[] ELSE ARRAY(
                        SELECT t.name FROM post_tags pt JOIN tags t ON t.id = pt.tag_id
                        WHERE pt.post_id = p.id ORDER BY t.name
                    ) END AS tags
             FROM totals
             LEFT JOIN page p ON true
             ORDER BY p.published_at DESC, p.id DESC",
            &[
                &(ARCHIVE_PAGE_SIZE as i64),
                &((i64::from(page) - 1) * ARCHIVE_PAGE_SIZE as i64),
            ],
        )
        .await
        .map_err(AppError::query)?;
    let (posts, total) = super::queries::split_page_rows(&rows, |row| ArchivePost {
        id: row.get("id"),
        title: row.get("title"),
        slug: row.get("slug"),
        published_at: row.get("published_at"),
        reading_time: row.get::<_, i32>("reading_time").max(1) as u32,
        tags: row.get("tags"),
    });
    let response = ArchiveResponse { posts, total };
    crate::cache::set_archive(cache_gen, page, response.clone()).await;
    Ok(response)
}

/// 某一年发布的篇数。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct YearCount {
    pub year: i32,
    pub count: i64,
}

/// 每年发布的篇数，按年份升序；中间没有文章的年份补 0。关于页的柱状图使用，
/// 在服务端聚合并随文章列表缓存一起失效。
#[cfg_attr(not(feature = "server"), server(PostsPerYear, endpoint = "posts_per_year", input = leptos::server_fn::codec::Json))]
pub async fn posts_per_year() -> Result<Vec<YearCount>, ApiError> {
    use crate::api::error::AppError;
    let (cache_gen, cached) = crate::cache::get_year_counts().await;
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let client = crate::db::pool::get_conn()
        .await
        .map_err(AppError::db_conn)?;
    let rows = client
        .query(
            "SELECT EXTRACT(YEAR FROM COALESCE(published_at, created_at))::int AS year, COUNT(*)
             FROM posts WHERE status = 'published' AND deleted_at IS NULL
             GROUP BY 1 ORDER BY 1",
            &[],
        )
        .await
        .map_err(AppError::query)?;
    let counts = fill_years(rows.iter().map(|r| (r.get(0), r.get(1))).collect());
    crate::cache::set_year_counts(cache_gen, counts.clone()).await;
    Ok(counts)
}

/// 补齐首尾之间缺失的年份（篇数为 0），柱状图才不会跳年。
#[cfg(any(feature = "server", test))]
fn fill_years(counts: Vec<(i32, i64)>) -> Vec<YearCount> {
    let (Some(&(first, _)), Some(&(last, _))) = (counts.first(), counts.last()) else {
        return Vec::new();
    };
    (first..=last)
        .map(|year| YearCount {
            year,
            count: counts
                .iter()
                .find(|(y, _)| *y == year)
                .map_or(0, |(_, n)| *n),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_years_are_filled_with_zero() {
        let years = fill_years(vec![(2020, 1), (2022, 12), (2023, 4)]);
        let shape: Vec<_> = years.iter().map(|y| (y.year, y.count)).collect();
        assert_eq!(shape, [(2020, 1), (2021, 0), (2022, 12), (2023, 4)]);
        assert!(fill_years(Vec::new()).is_empty());
    }
}
