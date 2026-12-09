//! 后台编辑器辅助接口：Mermaid 服务端预览与富文本往返渲染一致性守卫。

use crate::api::error::ApiError;

use crate::api::error::AppError;
use crate::api::markdown::renders_identically;

/// Mermaid 预览源码长度上限（字节）。
const MAX_MERMAID_SOURCE_LEN: usize = 20_000;

/// 渲染一张 Mermaid 图表，返回浅色、深色两份 SVG 的 HTML（`mermaid-light` / `mermaid-dark`）。
pub(crate) async fn render_mermaid_preview_request(
    headers: Option<&http::HeaderMap>,
    source: String,
) -> Result<String, ApiError> {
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

/// 富文本编辑器载入正文后比较原文与往返 Markdown：两者渲染出的 HTML 完全相同才返回 true。
pub(crate) async fn check_markdown_roundtrip_request(
    headers: Option<&http::HeaderMap>,
    original: String,
    roundtrip: String,
) -> Result<bool, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;
    let same = tokio::task::spawn_blocking(move || renders_identically(&original, &roundtrip))
        .await
        .map_err(|_| AppError::Internal("Markdown 渲染任务失败"))?;
    Ok(same)
}

#[cfg(test)]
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
    fn trailing_blank_lines_preserve_math_and_diagrams() {
        let original = include_str!("../../../benches/fixtures/all-features.md");
        let roundtrip = format!("{}\n\n\n", original.trim_end());
        assert_ne!(original, roundtrip);
        assert!(renders_identically(original, &roundtrip));
    }

    #[test]
    fn escaped_intraword_delimiters_are_not_lossy() {
        assert!(renders_identically("H~2~O 与 x^2^", "H\\~2\\~O 与 x^2\\^"));
    }
}
