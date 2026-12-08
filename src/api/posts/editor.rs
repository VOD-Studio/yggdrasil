//! 后台编辑器辅助接口：Mermaid 服务端预览与富文本往返渲染一致性守卫。

use crate::api::error::ApiError;

#[cfg(feature = "server")]
use crate::api::error::AppError;

/// Mermaid 预览源码长度上限（字节）。
#[cfg(feature = "server")]
const MAX_MERMAID_SOURCE_LEN: usize = 20_000;

admin_endpoint! {
    RenderMermaidPreview, "render_mermaid_preview", render_mermaid_preview_request(headers);
    /// 渲染一张 Mermaid 图表，返回浅色、深色两份 SVG 的 HTML（`mermaid-light` / `mermaid-dark`）。
    pub async fn render_mermaid_preview(source: String) -> Result<String, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        if source.len() > MAX_MERMAID_SOURCE_LEN {
            return Err(AppError::BadRequest("图表源码过长".into()).into());
        }
        let rendered = tokio::task::spawn_blocking(move || {
            crate::api::markdown::mermaid::render_diagram(&source, 0).map(|html| html.to_string())
        })
        .await
        .map_err(|_| AppError::Internal("图表渲染任务失败"))?;
        rendered.map_err(|e| AppError::BadRequest(e).into())
    }
}

admin_endpoint! {
    CheckMarkdownRoundtrip, "check_markdown_roundtrip", check_markdown_roundtrip_request(headers);
    /// 富文本编辑器载入正文后比较原文与往返 Markdown：两者渲染出的 HTML 完全相同才返回 true。
    pub async fn check_markdown_roundtrip(
        original: String,
        roundtrip: String,
    ) -> Result<bool, ApiError> {
        let _user = crate::api::auth::admin_user_request(headers).await?;
        let same = tokio::task::spawn_blocking(move || renders_identically(&original, &roundtrip))
            .await
            .map_err(|_| AppError::Internal("Markdown 渲染任务失败"))?;
        Ok(same)
    }
}

#[cfg(feature = "server")]
fn renders_identically(original: &str, roundtrip: &str) -> bool {
    use crate::api::markdown::render_markdown_enhanced as render;
    render(original).html == render(roundtrip).html
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::renders_identically;

    #[test]
    fn alert_marker_escaped_by_editor_is_lossy() {
        assert!(!renders_identically("> [!NOTE]\n> x", "> \\[!NOTE\\]\n> x"));
    }

    #[test]
    fn table_column_padding_is_not_lossy() {
        assert!(renders_identically(
            "| a | b |\n| --- | --- |\n| 1 | 2 |",
            "| a   | b   |\n| --- | --- |\n| 1   | 2   |"
        ));
    }

    #[test]
    fn escaped_intraword_delimiters_are_not_lossy() {
        assert!(renders_identically("H~2~O 与 x^2^", "H\\~2\\~O 与 x^2\\^"));
    }
}
