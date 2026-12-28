//! 新建与编辑文章共用服务端表单，编辑器只在写作页挂载。

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::api::{admin_stats, posts};
use crate::components::admin_layout::AdminPage;
use crate::components::{mascot::Mascot, post::post_meta::group_digits};
use crate::models::post::PostStatus;
use crate::models::user::SessionUser;
use crate::routes::Route;
use crate::static_assets;
use crate::utils::time::{to_local, ymd};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

const STARTERS: [(&str, &str, &str); 3] = [
    (
        "技术长文",
        "带目录与可运行代码",
        "## 背景\n\n要解决什么问题，为什么值得写。\n\n## 设计\n\n关键取舍与整体结构。\n\n## 实现\n\n```python runnable\nprint(\"hello\")\n```\n\n## 小结\n\n结论与后续。\n",
    ),
    (
        "读书笔记",
        "引用块与脚注",
        "> 摘录的原文。\n\n## 读后\n\n写下想法[^1]。\n\n[^1]: 出处：书名，页码。\n",
    ),
    ("空白", "从零开始", ""),
];

pub(super) async fn new_page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    document(uri, user, None).await
}

pub(super) async fn edit_page(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    Path(id): Path<String>,
) -> Response {
    document(uri, user, Some(id)).await
}

async fn document(
    uri: OriginalUri,
    user: Option<Extension<SessionUser>>,
    id: Option<String>,
) -> Response {
    let page = if id.is_some() {
        AdminPage::WriteEdit
    } else {
        AdminPage::Write
    };
    let Some(Extension(user)) = user else {
        return auth_error(uri, page);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let id = match id {
        Some(id) => match id.parse::<i32>() {
            Ok(id) => Some(id),
            Err(_) => {
                let counts = admin_stats::load_admin_nav_counts().await.ok();
                return render(&WriteDocument::new(
                    Document::new("页面不存在 · Yggdrasil", route),
                    AdminShell::new(page, Some(&user), counts),
                    WriteFrame {
                        initial: None,
                        route,
                        retry: String::new(),
                        invalid: true,
                    },
                ));
            }
        },
        None => None,
    };
    let (frame, counts) = tokio::join!(
        WriteFrame::load(route, id, user.id),
        admin_stats::load_admin_nav_counts()
    );
    render(&WriteDocument::new(
        Document::new("Yggdrasil Blog", route),
        AdminShell::new(page, Some(&user), counts.ok()),
        frame,
    ))
}

pub(super) async fn fragment(
    Path(id): Path<i32>,
    user: Option<Extension<SessionUser>>,
) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    render(&WriteFrame::load("", Some(id), user.id).await)
}

#[derive(Template)]
#[template(path = "admin/posts/admin_write.html")]
struct WriteDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    frame: WriteFrame<'a>,
    script: String,
}

impl<'a> WriteDocument<'a> {
    fn new(doc: Document<'a>, shell: AdminShell<'a>, frame: WriteFrame<'a>) -> Self {
        Self {
            doc,
            shell,
            frame,
            script: static_assets::url(static_assets::ADMIN_WRITE_JS),
        }
    }
}

#[derive(Template)]
#[template(path = "admin/posts/admin_write_editor.html")]
struct WriteFrame<'a> {
    initial: Option<WriteInitial>,
    route: &'a str,
    retry: String,
    invalid: bool,
}

impl<'a> WriteFrame<'a> {
    async fn load(route: &'a str, id: Option<i32>, owner: i32) -> Self {
        let (initial, retry) = match id {
            Some(id) => match posts::load_post_for_edit(id).await {
                Ok(post) => (
                    post.map(|post| WriteInitial::from_post(owner, post)),
                    String::new(),
                ),
                Err(_) => (None, format!("/admin/fragments/write/{id}")),
            },
            None => (
                Some(WriteInitial {
                    owner,
                    ..WriteInitial::default()
                }),
                String::new(),
            ),
        };
        Self {
            initial,
            route,
            retry,
            invalid: false,
        }
    }

    fn starters(&self) -> [(&'static str, &'static str, &'static str); 3] {
        STARTERS
    }

    fn panic_mascot(&self) -> &'static str {
        Mascot::Panic.src()
    }
}

/// 副本字段与已打开的旧编辑器共用同一份会话存储格式。
#[derive(Serialize)]
struct WriteDraft {
    title: String,
    summary: String,
    slug: String,
    tags: String,
    cover_image: String,
    status: &'static str,
    content: String,
}

impl Default for WriteDraft {
    fn default() -> Self {
        Self {
            title: String::new(),
            summary: String::new(),
            slug: String::new(),
            tags: String::new(),
            cover_image: String::new(),
            status: "draft",
            content: String::new(),
        }
    }
}

#[derive(Default, Serialize)]
struct WriteInitial {
    id: Option<i32>,
    owner: i32,
    published_at: Option<DateTime<Utc>>,
    updated_at: Option<DateTime<Utc>>,
    draft: WriteDraft,
}

impl WriteInitial {
    fn from_post(owner: i32, post: posts::EditablePost) -> Self {
        Self {
            id: Some(post.id),
            owner,
            published_at: post.published_at,
            updated_at: Some(post.updated_at),
            draft: WriteDraft {
                title: post.title,
                summary: post.summary.unwrap_or_default(),
                slug: post.slug,
                tags: post.tags.join(", "),
                cover_image: post.cover_image.unwrap_or_default(),
                status: post.status.as_str(),
                content: post.content_md,
            },
        }
    }

    fn json(&self) -> String {
        serde_json::to_string(self).expect("文章编辑器初始数据可以序列化")
    }

    fn preview(&self) -> String {
        Route::PostPreview {
            slug: self.draft.slug.clone(),
        }
        .to_string()
    }

    fn date(&self) -> Option<String> {
        self.published_at
            .filter(|_| self.published())
            .map(|date| ymd(&to_local(date), '.'))
    }

    fn published(&self) -> bool {
        self.draft.status == PostStatus::Published.as_str()
    }

    fn crumb(&self) -> &str {
        if !self.draft.title.trim().is_empty() {
            &self.draft.title
        } else if self.id.is_some() {
            "未命名"
        } else {
            "新建"
        }
    }

    fn tags(&self) -> Vec<&str> {
        self.draft
            .tags
            .split([',', '，', ';', '；'])
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .collect()
    }

    fn words(&self) -> String {
        let chars = self
            .draft
            .content
            .chars()
            .filter(|c| !c.is_whitespace())
            .count();
        format!(
            "{} 字 · 约 {} 分钟",
            group_digits(chars as u32),
            (chars / 300).max(1)
        )
    }

    fn cover_src(&self) -> String {
        let url = &self.draft.cover_image;
        if !url.starts_with("/uploads/") {
            return url.clone();
        }
        match url.split_once('?') {
            Some((path, _)) => format!("{path}?w=600"),
            None => format!("{url}?w=600"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_src_replaces_existing_query_with_valid_question_mark() {
        let mut init = WriteInitial::default();
        init.draft.cover_image = "/uploads/2026/08/a.webp?w=1200".into();
        assert_eq!(init.cover_src(), "/uploads/2026/08/a.webp?w=600");
        init.draft.cover_image = "/uploads/2026/08/a.webp".into();
        assert_eq!(init.cover_src(), "/uploads/2026/08/a.webp?w=600");
        init.draft.cover_image = "https://cdn.example/a.webp?x=1".into();
        assert_eq!(init.cover_src(), "https://cdn.example/a.webp?x=1");
    }
}
