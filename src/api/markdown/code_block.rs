//! 围栏代码块：runnable 标记解析与 `<pre><code>` 输出（syntect 高亮 / 可运行；mermaid 交给 [`super::mermaid`]）。

use std::fmt::Write as _;

/// 解析围栏 info：识别 `runnable` 标记与可选 ResourceLimits JSON 覆盖。
///
/// 仅在「标记为 runnable 且语言受支持」时返回 `(lang, html-escaped overrides JSON)`，
/// 供阅读器扫描 data-* 挂载运行器；其余情况返回 `None`。
pub(super) fn runnable_attrs(info: &str) -> Option<(String, String)> {
    let (lang, runnable, overrides) = crate::api::code_runner::languages::parse_fence_info(info);
    if runnable && crate::api::code_runner::languages::is_supported_lang(&lang) {
        // overrides 序列化为 JSON 后 HTML 转义，避免属性注入。
        let ov_json = overrides
            .map(|o| serde_json::to_string(&o).unwrap_or_default())
            .unwrap_or_default();
        let overrides_escaped = crate::utils::html::escape_html(&ov_json);
        Some((lang, overrides_escaped))
    } else {
        None
    }
}

/// 判断围栏 info 是否声明为 Mermaid 图表块。
pub(super) fn is_mermaid_fence(info: Option<&str>) -> bool {
    info.and_then(|l| l.split_whitespace().next()) == Some("mermaid")
}

/// 将普通（非 Mermaid）围栏代码块直接写入目标缓冲 `<pre><code>…</code></pre>`。
///
/// `info` 为围栏 info 字符串，`runnable` 为 [`runnable_attrs`] 的结果，`source` 为原始源码。
/// 所有属性值均经过 HTML 转义，输出可直接绕过二次 DOM 消毒。
pub(super) fn push_highlighted_code_block(
    html: &mut String,
    info: Option<&str>,
    runnable: Option<(String, String)>,
    source: &str,
) {
    // 围栏信息可能带修饰（`python runnable {...}`），只取首个语言 token。
    let highlight_lang = info.and_then(|lang| lang.split_whitespace().next());
    let highlighted = crate::highlight::server::highlight_code(source, highlight_lang);
    // 可运行代码块：在 <pre> 上挂 data-runnable / data-lang / data-overrides / data-source，
    // 阅读者（post_content.rs）客户端扫描这些标记原地挂载 CodeRunner 组件。
    // data-source 为 HTML 转义后的原始源码，供阅读器无损提取（避免反解高亮 HTML）。
    if let Some((lang, overrides_escaped)) = runnable {
        let source_escaped = crate::utils::html::escape_html(source);
        let _ = write!(
            html,
            r#"<pre data-runnable="true" data-lang="{lang}" data-overrides="{overrides_escaped}" data-source="{source_escaped}"><code class="language-{lang}">"#
        );
    } else {
        html.push_str("<pre><code");
        if let Some(clean_lang) = highlight_lang {
            if !clean_lang.is_empty() {
                let escaped_lang = crate::utils::html::escape_html(clean_lang);
                let _ = write!(html, " class=\"language-{escaped_lang}\"");
            }
        }
        html.push('>');
    }
    html.push_str(&highlighted);
    html.push_str("</code></pre>");
}
