//! 文章评论列表的 HTML 片段。回复表单只在读者展开时挂载。

use askama::Template;

use crate::api::comments::CommentTreeResponse;
use crate::components::enhance_assets::MarkdownStyles;
use crate::models::comment::PublicComment;
use crate::static_assets;

#[derive(Template)]
#[template(path = "pages/article/article_comment_rows.html")]
pub(super) struct CommentRows {
    rows: Vec<CommentRow>,
    count: i64,
    highlight: Option<String>,
    katex: Option<String>,
}

impl CommentRows {
    pub(super) fn new(response: CommentTreeResponse) -> Self {
        let mut styles = MarkdownStyles::default();
        let rows = response
            .comments
            .into_iter()
            .map(|comment| {
                if let Some(html) = &comment.content_html {
                    styles.include(MarkdownStyles::for_html(html));
                }
                CommentRow::new(comment)
            })
            .collect();
        Self {
            rows,
            count: response.count,
            highlight: styles
                .highlight
                .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
            katex: styles
                .katex
                .then(|| static_assets::url(static_assets::KATEX_CSS)),
        }
    }
}

struct CommentRow {
    comment: PublicComment,
    depth: i32,
    indent: i32,
    initial: String,
}

impl CommentRow {
    fn new(comment: PublicComment) -> Self {
        let depth = if comment.parent_id.is_none() {
            0
        } else {
            comment.depth
        };
        let initial = comment
            .author_name
            .chars()
            .next()
            .map(|initial| initial.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_owned());
        Self {
            comment,
            depth,
            indent: (depth.min(5) - 1).max(0),
            initial,
        }
    }

    fn author_url(&self) -> Option<&str> {
        self.comment
            .author_url
            .as_deref()
            .filter(|url| !url.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_rows_escape_identity_and_keep_thread_metadata() {
        let response = CommentTreeResponse {
            count: 1,
            comments: vec![PublicComment {
                id: 3,
                parent_id: Some(1),
                depth: 12,
                author_name: "<读者>".into(),
                author_url: None,
                avatar_url: String::new(),
                is_author: false,
                content_html: Some("<p>正文</p>".into()),
                created_at: "刚刚".into(),
                created_at_iso: "2026-12-08T00:00:00+00:00".into(),
            }],
        };
        let html = CommentRows::new(response).render().unwrap();
        assert!(html.contains(r#"data-count="1""#));
        assert!(html.contains(r#"data-comment-id="3" data-parent-id="1" data-indent="4""#));
        assert!(html.contains(r#"style="--comment-indent: 4;""#));
        assert!(html.contains("<p>正文</p>"));
        assert!(!html.contains("<读者>"));
    }
}
