//! 评论管理页面提供服务端首屏与局部列表，回复继续使用原有发表接口。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::Deserialize;

use crate::api::admin_stats;
use crate::api::comments::{self, CommentCounts};
use crate::components::admin_layout::AdminPage;
use crate::components::ui::IconName;
use crate::models::comment::{AdminComment, CommentStatus};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{hm, to_local, ymd};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

const PAGE_SIZE: i32 = 20;

#[derive(Deserialize)]
pub(super) struct StatusQuery {
    status: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct CommentsQuery {
    status: Option<String>,
    page: Option<i32>,
}

pub(super) async fn page(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    Query(query): Query<StatusQuery>,
) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::AdminComments);
    };
    let path = uri.0.path().trim_end_matches('/');
    let page = path
        .strip_prefix("/admin/comments/")
        .and_then(|page| page.parse::<i32>().ok())
        .unwrap_or(1)
        .max(1);
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (panel, counts) = tokio::join!(
        CommentsPanel::load(page, query.status),
        admin_stats::load_admin_nav_counts(),
    );
    render(&CommentsDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::AdminComments, Some(&user), counts.ok()),
        panel,
        script: static_assets::url(static_assets::ADMIN_COMMENTS_JS),
    })
}

pub(super) async fn fragment(
    user: Option<Extension<SessionUser>>,
    Query(query): Query<CommentsQuery>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    render(&CommentsPanel::load(query.page.unwrap_or(1).max(1), query.status).await)
}

#[derive(Template)]
#[template(path = "admin/comments/admin_comments.html")]
struct CommentsDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    panel: CommentsPanel,
    script: String,
}

#[derive(Template)]
#[template(path = "admin/comments/admin_comments_rows.html")]
struct CommentsPanel {
    status: String,
    page: i32,
    rows: Vec<CommentRow>,
    total: i64,
    counts: CommentCounts,
    failed: bool,
    tabs: [(&'static str, &'static str, i64); 4],
}

impl CommentsPanel {
    async fn load(page: i32, status: Option<String>) -> Self {
        let status =
            status.filter(|s| matches!(s.as_str(), "pending" | "approved" | "spam" | "trash"));
        let (status, rows, total, counts, failed) =
            match comments::load_admin_comments_page(page, status.clone()).await {
                Ok((status, data)) => (
                    status,
                    data.comments.into_iter().map(CommentRow::new).collect(),
                    data.total,
                    data.counts,
                    false,
                ),
                Err(_) => (
                    status.unwrap_or_default(),
                    Vec::new(),
                    0,
                    CommentCounts::default(),
                    true,
                ),
            };
        Self {
            status,
            page,
            rows,
            total,
            counts,
            failed,
            tabs: [
                ("pending", "待审", counts.pending),
                ("approved", "已通过", counts.approved),
                ("spam", "垃圾", counts.spam),
                ("trash", "回收站", counts.trash),
            ],
        }
    }

    fn pages(&self) -> i32 {
        ((self.total + i64::from(PAGE_SIZE) - 1) / i64::from(PAGE_SIZE)).max(1) as i32
    }

    fn range(&self) -> String {
        if self.pages() == 1 {
            format!("共 {} 条", self.total)
        } else {
            let first = i64::from(self.page - 1) * i64::from(PAGE_SIZE) + 1;
            let last = (i64::from(self.page) * i64::from(PAGE_SIZE)).min(self.total);
            format!("第 {first}–{last} 条，共 {} 条", self.total)
        }
    }

    fn info(&self) -> String {
        if self.failed {
            String::new()
        } else {
            format!(
                "{} 条 · 待审 {}",
                self.counts.pending + self.counts.approved + self.counts.spam,
                self.counts.pending
            )
        }
    }

    fn empty(&self) -> (IconName, &'static str, &'static str) {
        match self.status.as_str() {
            "pending" => (
                IconName::Inbox,
                "没有待审评论",
                "新评论需要审核时会出现在这里。",
            ),
            "spam" => (
                IconName::Shield,
                "没有垃圾评论",
                "被标为垃圾的评论会集中在这里。",
            ),
            "trash" => (
                IconName::Trash,
                "回收站是空的",
                "移到回收站的评论可以在这里恢复。",
            ),
            _ => (
                IconName::MessageSquare,
                "还没有评论",
                "读者的评论通过审核后会出现在这里。",
            ),
        }
    }
}

struct CommentRow {
    comment: AdminComment,
    selection_label: String,
    initial: String,
    site: Option<String>,
    text: String,
    images: Vec<String>,
    actions: &'static [(&'static str, &'static str)],
}

impl CommentRow {
    fn new(comment: AdminComment) -> Self {
        let (text, images) = split_images(&comment.content_md);
        let initial = comment
            .author_name
            .chars()
            .next()
            .map_or_else(String::new, |letter| letter.to_uppercase().collect());
        let site = comment
            .author_url
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .map(|url| {
                url.trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_owned()
            });
        let actions: &[_] = match comment.status {
            CommentStatus::Pending => &[
                ("approved", "通过"),
                ("spam", "标为垃圾"),
                ("trash", "移到回收站"),
            ],
            CommentStatus::Approved => &[
                ("reply", "回复"),
                ("spam", "标为垃圾"),
                ("trash", "移到回收站"),
            ],
            CommentStatus::Spam => &[("approved", "不是垃圾"), ("trash", "移到回收站")],
            CommentStatus::Trash => &[("restore", "恢复为待审")],
        };
        Self {
            selection_label: format!("选择 {} 的评论", comment.author_name),
            comment,
            initial,
            site,
            text,
            images,
            actions,
        }
    }

    fn iso(&self) -> String {
        self.comment.created_at.to_rfc3339()
    }

    fn date(&self) -> String {
        let local = to_local(self.comment.created_at);
        format!("{} {}", ymd(&local, '-'), hm(&local))
    }
}

/// 仅接受站内 `/uploads/` 素材图片作为后台评论缩略图，剥离已有查询串与片段，
/// 防止匿名评论中的 `javascript:`/`data:` 或外链追踪地址进入后台 `<a href>` / `<img src>`。
fn safe_comment_preview_image(raw: &str) -> Option<String> {
    let url = raw.split_whitespace().next().unwrap_or(raw);
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    if !clean.starts_with("/uploads/")
        || clean.len() <= "/uploads/".len()
        || clean.contains("..")
        || clean
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '\\'))
    {
        return None;
    }
    Some(clean.to_owned())
}

/// 保留历史评论的纯文字布局，仅将安全的站内上传图片提取为缩略图展示。
fn split_images(md: &str) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut images = Vec::new();
    let mut rest = md;
    while let Some(start) = rest.find("![") {
        let after = &rest[start..];
        let parsed = after.find("](").and_then(|mid| {
            let tail = &after[mid + 2..];
            tail.find(')')
                .map(|end| (mid + 2 + end + 1, tail[..end].trim()))
        });
        match parsed {
            Some((len, url)) => {
                if let Some(safe) = safe_comment_preview_image(url) {
                    text.push_str(&rest[..start]);
                    images.push(safe);
                } else {
                    text.push_str(&rest[..start + len]);
                }
                rest = &rest[start + len..];
            }
            None => {
                text.push_str(&rest[..start + 2]);
                rest = &rest[start + 2..];
            }
        }
    }
    text.push_str(rest);
    (text.trim().to_owned(), images)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_images_pulls_markdown_images_out_of_text() {
        let (text, images) = split_images("看图 ![截图](/uploads/a.webp) 就懂了");
        assert_eq!(text, "看图  就懂了");
        assert_eq!(images, ["/uploads/a.webp"]);
        let (text, images) = split_images("![](/uploads/b.webp \"标题\")");
        assert_eq!(text, "");
        assert_eq!(images, ["/uploads/b.webp"]);
        let (text, images) = split_images("不是图片 ![没有地址]");
        assert_eq!(text, "不是图片 ![没有地址]");
        assert!(images.is_empty());

        // 带 query 的站内上传图应剥离 query，防止拼接 `?thumb=240x240` 时生成双问号 URL。
        let (_, images) = split_images("![图](/uploads/c.webp?w=800)");
        assert_eq!(images, ["/uploads/c.webp"]);

        // 危险协议与外链不得提取为后台 `<a href>` / `<img src>` 预览图。
        for unsafe_md in [
            "![xss](javascript:alert(1))",
            "![data](data:text/html,<script>alert(1)</script>)",
            "![ext](https://evil.example/track.png)",
            "![trav](/uploads/../etc/passwd)",
        ] {
            let (_, images) = split_images(unsafe_md);
            assert!(images.is_empty(), "不得提取危险图片链接: {unsafe_md}");
        }
    }
}
