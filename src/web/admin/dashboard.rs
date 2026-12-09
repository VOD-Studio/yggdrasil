//! 仪表盘数据和各面板的首屏、重试共用模板。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use chrono::{Datelike, Timelike};

use crate::api::{admin_stats, comments, database, posts};
use crate::components::admin_layout::AdminPage;
use crate::models::comment::{AdminComment, CommentStatus};
use crate::models::post::{MonthCount, PostListItem, PostStats, Tag};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{hm, local_now, md, to_local};

use super::{auth_error, AdminShell, Avatar};
use crate::web::{render, Document};

pub(super) async fn page(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    headers: HeaderMap,
) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Dashboard);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let dashboard = Dashboard::load(&user, &headers).await;
    let shell = AdminShell::new(AdminPage::Dashboard, Some(&user), dashboard.counts);
    render(&DashboardPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell,
        dashboard,
        script: static_assets::url(static_assets::DASHBOARD_JS),
    })
}

pub(super) async fn fragment(user: Option<Extension<SessionUser>>, headers: HeaderMap) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    render(&Dashboard::load(&user, &headers).await)
}

#[derive(Template)]
#[template(path = "admin/dashboard/admin_dashboard.html")]
struct DashboardPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    dashboard: Dashboard,
    script: String,
}

#[derive(Template)]
#[template(path = "admin/dashboard/admin_dashboard_content.html")]
struct Dashboard {
    version: &'static str,
    name: String,
    greeting: String,
    date: String,
    stats: Option<PostStats>,
    counts: Option<admin_stats::AdminNavCounts>,
    tags: Option<Vec<Tag>>,
    posts: Option<Vec<PostListItem>>,
    comments: Option<Vec<AdminComment>>,
    backup: Option<String>,
}

impl Dashboard {
    async fn load(user: &SessionUser, headers: &HeaderMap) -> Self {
        let headers = Some(headers);
        let (stats, counts, recent, comments, tags, backups) = tokio::join!(
            posts::load_post_stats(),
            admin_stats::load_admin_nav_counts(),
            posts::list_posts_request(headers, 1, 5, Default::default()),
            comments::get_all_comments_request(headers, 1, None),
            posts::list_tags(),
            database::backup::list_backups_request(headers),
        );
        let name = user.display_name.as_deref().unwrap_or(&user.username);
        let now = local_now();
        Self {
            version: env!("CARGO_PKG_VERSION"),
            name: name.to_owned(),
            greeting: format!("{}，{name}", greeting(now.hour())),
            date: format!(
                "{} 月 {} 日 {}",
                now.month(),
                now.day(),
                weekday_label(now.weekday())
            ),
            stats: stats.ok(),
            counts: counts.ok(),
            tags: tags.ok().map(|result| result.tags),
            posts: recent.ok().map(|result| result.posts),
            comments: comments
                .ok()
                .map(|result| result.comments.into_iter().take(4).collect()),
            backup: backups.ok().map(|list| {
                list.iter()
                    .filter_map(|backup| backup.created_at.as_deref())
                    .max()
                    .map(crate::utils::time::format_relative_time_iso)
                    .unwrap_or_else(|| "还没有备份".to_owned())
            }),
        }
    }

    fn tiles(&self) -> [Tile; 4] {
        let stats = self.stats.as_ref();
        let tags = self.tags.as_ref();
        [
            Tile {
                label: "已发布",
                href: Some("/admin/posts"),
                value: stats.map(|s| s.published.to_string()),
                meta: stats.map(|s| format!("近 30 天新增 {}", s.recent_30d)),
                alert: false,
            },
            Tile {
                label: "草稿",
                href: Some("/admin/posts"),
                value: stats.map(|s| s.drafts.to_string()),
                meta: stats.map(|s| {
                    if s.drafts == 0 {
                        "没有未完成的草稿"
                    } else {
                        "等你写完"
                    }
                    .to_owned()
                }),
                alert: false,
            },
            Tile {
                label: "评论",
                href: Some("/admin/comments"),
                value: self.counts.map(|s| s.comments.to_string()),
                meta: self.counts.map(|s| format!("待审 {}", s.pending_comments)),
                alert: self.counts.is_some_and(|s| s.pending_comments > 0),
            },
            Tile {
                label: "标签",
                href: None,
                value: tags.map(|list| {
                    list.iter()
                        .filter(|tag| tag.post_count > 0)
                        .count()
                        .to_string()
                }),
                meta: tags.map(|list| {
                    top_tag(list).map_or_else(
                        || "还没有标签".to_owned(),
                        |tag| format!("最常用：{}", tag.name),
                    )
                }),
                alert: false,
            },
        ]
    }

    fn plot(&self, stats: &PostStats) -> Plot {
        let max = chart_max(&stats.monthly_published);
        let bars = stats
            .monthly_published
            .iter()
            .enumerate()
            .map(|(index, month)| Bar {
                month: month.month,
                label: format!("{} 年 {} 月 · {} 篇", month.year, month.month, month.count),
                pct: format!("{:.1}%", month.count as f64 / max as f64 * 100.0),
                zero: month.count == 0,
                current: index + 1 == stats.monthly_published.len(),
            })
            .collect();
        Plot {
            bars,
            grid: [max, max * 3 / 4, max / 2, max / 4, 0],
        }
    }

    fn total(&self, stats: &PostStats) -> i64 {
        stats
            .monthly_published
            .iter()
            .map(|month| month.count)
            .sum()
    }

    fn post_date(&self, post: &PostListItem) -> (String, String) {
        let utc = post.published_at.unwrap_or(post.created_at);
        let t = to_local(utc);
        (utc.to_rfc3339(), format!("{} {}", md(&t, '-'), hm(&t)))
    }

    fn comment_date(&self, comment: &AdminComment) -> String {
        md(&to_local(comment.created_at), '-')
    }

    fn comment_avatar<'a>(&self, comment: &'a AdminComment) -> Avatar<'a> {
        Avatar::new(&comment.author_name, &comment.avatar_url)
    }

    fn comment_text(&self, comment: &AdminComment) -> String {
        comment_preview(&comment.content_md)
    }

    fn pending(&self, comment: &AdminComment) -> bool {
        comment.status == CommentStatus::Pending
    }
}

struct Tile {
    label: &'static str,
    href: Option<&'static str>,
    value: Option<String>,
    meta: Option<String>,
    alert: bool,
}

struct Plot {
    bars: Vec<Bar>,
    grid: [i64; 5],
}

struct Bar {
    month: u32,
    label: String,
    pct: String,
    zero: bool,
    current: bool,
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        5..=10 => "早上好",
        11..=12 => "中午好",
        13..=17 => "下午好",
        _ => "晚上好",
    }
}

fn weekday_label(weekday: chrono::Weekday) -> &'static str {
    use chrono::Weekday::*;
    match weekday {
        Mon => "周一",
        Tue => "周二",
        Wed => "周三",
        Thu => "周四",
        Fri => "周五",
        Sat => "周六",
        Sun => "周日",
    }
}

/// 柱图纵轴上限：取最大值向上凑到 4 的倍数，网格线落在整数上；全为 0 时为 4。
fn chart_max(months: &[MonthCount]) -> i64 {
    let max = months.iter().map(|m| m.count).max().unwrap_or(0).max(1);
    (max + 3) / 4 * 4
}

/// 使用最多的标签。
fn top_tag(tags: &[Tag]) -> Option<&Tag> {
    tags.iter()
        .filter(|t| t.post_count > 0)
        .max_by(|a, b| a.post_count.cmp(&b.post_count).then(b.name.cmp(&a.name)))
}

/// 评论正文的一行预览：去掉图片与常见 Markdown 记号，只有图片的评论显示「\[图片\]」。
fn comment_preview(md: &str) -> String {
    let mut text = String::new();
    let mut rest = md;
    // 图片 `![alt](url)` 整段去掉。
    while let Some(start) = rest.find("![") {
        text.push_str(&rest[..start]);
        let tail = &rest[start..];
        match tail.find(')') {
            Some(end) if tail[..end].contains("](") => rest = &tail[end + 1..],
            _ => {
                text.push_str("![");
                rest = &tail[2..];
            }
        }
    }
    text.push_str(rest);
    let text: String = text
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '#' | '>'))
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        "[图片]".to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn months(counts: &[i64]) -> Vec<MonthCount> {
        counts
            .iter()
            .enumerate()
            .map(|(i, &count)| MonthCount {
                year: 2026,
                month: i as u32 + 1,
                count,
            })
            .collect()
    }

    #[test]
    fn chart_max_rounds_up_to_quarter_gridlines() {
        assert_eq!(chart_max(&months(&[0, 0])), 4);
        assert_eq!(chart_max(&months(&[3, 1])), 4);
        assert_eq!(chart_max(&months(&[5])), 8);
        assert_eq!(chart_max(&[]), 4);
    }

    #[test]
    fn top_tag_prefers_count_then_name() {
        let tags = vec![
            Tag {
                id: 0,
                name: "Go".into(),
                post_count: 2,
            },
            Tag {
                id: 0,
                name: "Rust".into(),
                post_count: 5,
            },
            Tag {
                id: 0,
                name: "Axum".into(),
                post_count: 5,
            },
        ];
        assert_eq!(top_tag(&tags).map(|t| t.name.as_str()), Some("Axum"));
        assert!(top_tag(&[]).is_none());
    }

    #[test]
    fn greeting_follows_local_hour() {
        assert_eq!(greeting(8), "早上好");
        assert_eq!(greeting(12), "中午好");
        assert_eq!(greeting(15), "下午好");
        assert_eq!(greeting(23), "晚上好");
        assert_eq!(greeting(3), "晚上好");
    }

    #[test]
    fn comment_preview_strips_markdown_and_marks_images() {
        assert_eq!(comment_preview("**好**  文章"), "好 文章");
        assert_eq!(comment_preview("![](/uploads/a.webp)"), "[图片]");
    }
}
