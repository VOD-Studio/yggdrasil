//! HTML 消毒器。
//!
//! 基于 lol_html 清理不受信任的 HTML，限制允许的 tag/attribute/URL scheme，
//! 分别提供文章正文（`clean_html`）与评论（`clean_comment_html`）两套白名单策略。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use std::sync::LazyLock;

/// 仅在存在大写字符时分配小写副本，全小写输入零分配。
#[inline]
fn to_lower_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

static DEFAULT_ALLOWED_TAGS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "a",
        "abbr",
        "acronym",
        "area",
        "article",
        "aside",
        "b",
        "bdi",
        "bdo",
        "blockquote",
        "br",
        "caption",
        "center",
        "cite",
        "code",
        "col",
        "colgroup",
        "data",
        "dd",
        "del",
        "details",
        "dfn",
        "div",
        "dl",
        "dt",
        "em",
        "figcaption",
        "figure",
        "footer",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "header",
        "hgroup",
        "hr",
        "i",
        "img",
        "ins",
        // input 仅用于 pulldown-cmark 任务列表渲染的 checkbox;
        // element_handler 会强制校验 type="checkbox",其余 type 一律整体移除。
        "input",
        "kbd",
        "li",
        "map",
        "mark",
        "nav",
        "ol",
        "p",
        "pre",
        "q",
        "rp",
        "rt",
        "rtc",
        "ruby",
        "s",
        "samp",
        "section",
        "small",
        "span",
        "strike",
        "strong",
        "sub",
        "summary",
        "sup",
        // svg / path 仅用于 KaTeX 服务端数学公式渲染 (根号、矩阵竖线、大括号、矢量箭头等);
        // 属性仅放行 ViewBox / d 等绘图属性，script/style 标签由 CLEAN_CONTENT_TAGS 强行清除。
        "svg",
        "path",
        "table",
        "tbody",
        "td",
        "th",
        "thead",
        "time",
        "tr",
        "tt",
        "u",
        "ul",
        "var",
        "wbr",
    ])
});

/// 必须连同内容整块删除的标签：包含 HTML5 所有 RCDATA/RAWTEXT/PlainText 及 SVG 元数据容器，
/// 避免 lol_html 切换分词器后 `remove_and_keep_content` 把内部文本还原为活体 HTML/脚本。
static CLEAN_CONTENT_TAGS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "script",
        "style",
        "textarea",
        "title",
        "xmp",
        "iframe",
        "noembed",
        "noframes",
        "noscript",
        "plaintext",
        "desc",
        "foreignobject",
    ])
});

static DEFAULT_ALLOWED_SCHEMES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "bitcoin",
        "ftp",
        "ftps",
        "geo",
        "http",
        "https",
        "im",
        "irc",
        "ircs",
        "magnet",
        "mailto",
        "mms",
        "mx",
        "news",
        "nntp",
        "openpgp4fpr",
        "sip",
        "sms",
        "smsto",
        "ssh",
        "tel",
        "url",
        "webcal",
        "wtai",
        "xmpp",
    ])
});

/// 评论允许的标签：在默认集合基础上移除 details / summary。
/// img 保留（评论区支持图片）：src 仍受 is_safe_url 约束（仅白名单 scheme
/// 或站内相对路径），data URI 禁用，事件属性全量剔除。
static COMMENT_ALLOWED_TAGS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut set = DEFAULT_ALLOWED_TAGS.clone();
    set.remove("details");
    set.remove("summary");
    set
});

/// 判断 data URI 是否属于安全图片类型。
///
/// 当前两套策略均设 `allow_data_uri: false`，保留作为防御纵深，确保即便放开也拒绝 `data:text/html` 等非图片类型。
fn is_safe_data_uri(url: &str) -> bool {
    // data URI 只允许安全的图片类型；禁止 data:text/html、data:application/javascript 等。
    let url = url.trim();
    let Some(rest) = url.strip_prefix("data:") else {
        return false;
    };
    let media_type = rest.split(',').next().unwrap_or("");
    let media_type = media_type.split(';').next().unwrap_or("").trim();
    matches!(
        media_type.to_lowercase().as_str(),
        "image/png"
            | "image/jpeg"
            | "image/jpg"
            | "image/gif"
            | "image/webp"
            | "image/avif"
            | "image/bmp"
            | "image/tiff"
            | "image/svg+xml"
    )
}

fn is_safe_url(url: &str, allowed_schemes: &HashSet<&str>, allow_data_uri: bool) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return true;
    }
    // 锚点（#开头）优先放行：fragment 内的冒号不是 scheme 分隔符
    // （如脚注锚点 #fn:label），不应被下面的 scheme 解析误判。
    // 仍显式拒绝 javascript:/vbscript:（虽以 # 开头不可能，但保持防御一致）。
    if trimmed.starts_with('#') {
        return true;
    }
    // 站内相对路径优先放行（含路径或查询串里带 `:` 的情况，如 `/notes/2026:intro`），
    // 同时拒绝 `//evil.com` 协议相对外链。
    if trimmed.starts_with('/') {
        return !trimmed.starts_with("//");
    }
    // 解析 scheme 并与白名单对比；未知 scheme 默认拒绝。
    if let Some(colon_pos) = trimmed.find(':') {
        let scheme = &trimmed[..colon_pos];
        if scheme.bytes().any(|b| b.is_ascii_whitespace()) {
            return false;
        }
        let scheme_lower = to_lower_cow(scheme);
        let scheme_str: &str = &scheme_lower;
        if scheme_str == "javascript" || scheme_str == "vbscript" {
            return false;
        }
        if allowed_schemes.contains(scheme_str) {
            return true;
        }
        if scheme_str == "data" {
            return allow_data_uri && is_safe_data_uri(trimmed);
        }
        // 任何其它 scheme 均拒绝：file://、blob://、about:blank 等。
        return false;
    }
    false
}

/// 仅允许 KaTeX 排版与 blur-up 占位（`--ar`）所需的无害内联样式属性，
/// 阻止 `position:fixed` / `z-index` / `inset` 点击劫持及 `url(...)` 外链请求。
fn sanitize_inline_style(raw: &str) -> Option<String> {
    const ALLOWED_PROPS: &[&str] = &[
        "--ar",
        "background-color",
        "border-bottom-width",
        "border-color",
        "border-style",
        "border-top-width",
        "border-width",
        "bottom",
        "color",
        "font-size",
        "height",
        "left",
        "line-height",
        "margin",
        "margin-bottom",
        "margin-left",
        "margin-right",
        "margin-top",
        "max-width",
        "min-width",
        "padding",
        "padding-bottom",
        "padding-left",
        "padding-right",
        "padding-top",
        "right",
        "top",
        "transform",
        "vertical-align",
        "width",
    ];
    let mut kept = Vec::new();
    for decl in raw.split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop_lower = prop.trim().to_ascii_lowercase();
        let val_trimmed = val.trim();
        if val_trimmed.is_empty() || ALLOWED_PROPS.binary_search(&prop_lower.as_str()).is_err() {
            continue;
        }
        let val_lower = val_trimmed.to_ascii_lowercase();
        if val_lower.contains("url(")
            || val_lower.contains("expression(")
            || val_lower.contains("@import")
            || val_lower.contains("javascript:")
            || val_lower.contains('\\')
            || val_lower.contains("/*")
        {
            continue;
        }
        kept.push(format!("{prop_lower}:{val_trimmed}"));
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(";"))
    }
}

type TagAttrs = HashMap<&'static str, HashSet<&'static str>>;

/// 所有策略共用的 tag→attrs 基表；各策略的 `extra_tag_attrs` 在其上合并。
static BASE_TAG_ATTRS: LazyLock<TagAttrs> = LazyLock::new(|| {
    let base: [(&'static str, &[&'static str]); 18] = [
        ("a", &["href", "hreflang"]),
        ("bdo", &["dir"]),
        ("blockquote", &["cite"]),
        ("col", &["align", "char", "charoff", "span"]),
        ("colgroup", &["align", "char", "charoff", "span"]),
        ("del", &["cite", "datetime"]),
        ("hr", &["align", "size", "width"]),
        ("img", &["align", "alt", "height", "src", "width"]),
        ("ins", &["cite", "datetime"]),
        ("ol", &["start"]),
        ("q", &["cite"]),
        ("table", &["align", "char", "charoff", "summary"]),
        ("tbody", &["align", "char", "charoff"]),
        (
            "td",
            &["align", "char", "charoff", "colspan", "headers", "rowspan"],
        ),
        ("tfoot", &["align", "char", "charoff"]),
        (
            "th",
            &[
                "align", "char", "charoff", "colspan", "headers", "rowspan", "scope",
            ],
        ),
        ("thead", &["align", "char", "charoff"]),
        ("tr", &["align", "char", "charoff"]),
    ];
    base.into_iter()
        .map(|(tag, attrs)| (tag, attrs.iter().copied().collect()))
        .collect()
});

/// HTML 消毒配置：白名单 tag/attribute、允许 URL scheme 与链接 rel。
///
/// 属性表在构造时与基表合并一次，配合下方 `static` 策略实例，
/// 热路径上的 `sanitize()` 不再逐次重建集合。
struct SanitizerConfig {
    allowed_tags: &'static HashSet<&'static str>,
    generic_attrs: HashSet<&'static str>,
    tag_attrs: TagAttrs,
    allowed_schemes: &'static HashSet<&'static str>,
    allow_data_uri: bool,
    link_rel: Option<&'static str>,
    remove_tags: &'static HashSet<&'static str>,
}

impl SanitizerConfig {
    /// 合并通用属性（固定含 `lang`、`title`）与 tag 专属属性到基表。
    fn with_attrs(
        allowed_tags: &'static HashSet<&'static str>,
        extra_generic_attrs: &[&'static str],
        extra_tag_attrs: &[(&'static str, &[&'static str])],
        link_rel: &'static str,
    ) -> Self {
        let generic_attrs = extra_generic_attrs
            .iter()
            .copied()
            .chain(["lang", "title"])
            .collect();
        let mut tag_attrs = BASE_TAG_ATTRS.clone();
        for (tag, attrs) in extra_tag_attrs {
            tag_attrs
                .entry(*tag)
                .or_default()
                .extend(attrs.iter().copied());
        }
        Self {
            allowed_tags,
            generic_attrs,
            tag_attrs,
            allowed_schemes: &DEFAULT_ALLOWED_SCHEMES,
            allow_data_uri: false,
            link_rel: Some(link_rel),
            remove_tags: &CLEAN_CONTENT_TAGS,
        }
    }
}

fn sanitize(input: &str, config: &SanitizerConfig) -> String {
    let allowed_tags = config.allowed_tags;
    let remove_tags = config.remove_tags;
    let generic_attrs = &config.generic_attrs;
    let tag_attrs_map = &config.tag_attrs;
    let allowed_schemes = config.allowed_schemes;
    let allow_data_uri = config.allow_data_uri;
    let link_rel = config.link_rel;

    let element_handler = move |el: &mut lol_html::html_content::Element| {
        let raw_tag = el.tag_name();
        let tag_lower = to_lower_cow(&raw_tag);
        let tag: &str = &tag_lower;

        if remove_tags.contains(tag) {
            el.remove();
            return Ok(());
        }

        if !allowed_tags.contains(tag) {
            el.remove_and_keep_content();
            return Ok(());
        }

        let tag_allowed = tag_attrs_map.get(tag);
        let is_input = tag == "input";
        let mut attrs_to_remove: Vec<String> = Vec::new();
        let mut style_replacement: Option<String> = None;

        for attr in el.attributes() {
            let name = attr.name();
            let name_lower = to_lower_cow(&name);
            let name_str: &str = &name_lower;
            // 仅保留白名单属性；对 href/src/cite 额外校验 URL 安全性，对 style 过滤危险声明。
            let is_allowed = generic_attrs.contains(name_str)
                || tag_allowed.is_some_and(|attrs| attrs.contains(name_str));
            if is_allowed {
                if name_str == "href" || name_str == "src" || name_str == "cite" {
                    let val = attr.value();
                    if !is_safe_url(&val, allowed_schemes, allow_data_uri) {
                        attrs_to_remove.push(name);
                        continue;
                    }
                }
                if name_str == "style" {
                    let val = attr.value();
                    match sanitize_inline_style(&val) {
                        Some(cleaned) if cleaned != val => style_replacement = Some(cleaned),
                        Some(_) => {}
                        None => {
                            attrs_to_remove.push(name);
                            continue;
                        }
                    }
                }
                // input 的 type 必须是 checkbox，其余取值（image/text/...）一概删除；
                // 缺失 type 的 input 由下面的兜底逻辑整标签移除。
                if is_input
                    && name_str == "type"
                    && !attr.value().trim().eq_ignore_ascii_case("checkbox")
                {
                    attrs_to_remove.push(name);
                }
            } else {
                attrs_to_remove.push(name);
            }
        }

        for attr_name in attrs_to_remove {
            el.remove_attribute(&attr_name);
        }
        if let Some(style) = style_replacement {
            let _ = el.set_attribute("style", &style);
        }

        if tag == "a" {
            if let Some(rel) = link_rel {
                let needs_set = el.get_attribute("rel").as_deref() != Some(rel);
                if needs_set {
                    el.set_attribute("rel", rel).ok();
                }
            }
        }

        // input 兜底：无有效 type="checkbox" 时整标签移除（void 元素无正文内容）。
        if is_input {
            let type_ok = el
                .get_attribute("type")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("checkbox"));
            if !type_ok {
                el.remove();
                return Ok(());
            }
        }

        Ok(())
    };

    let settings = lol_html::RewriteStrSettings::new()
        .append_element_content_handler(lol_html::element!("*", element_handler))
        .append_document_content_handler(lol_html::doc_comments!(|c| {
            c.remove();
            Ok(())
        }));

    lol_html::rewrite_str(input, settings).unwrap_or_else(|e| {
        // 静默返回空串会整篇丢弃正文，记录错误以便排查。
        tracing::error!(error = ?e, input_len = input.len(), "HTML 清理失败，回退空串会丢弃正文");
        String::new()
    })
}

/// KaTeX 数学公式服务端渲染产出的共享白名单属性（正文与评论共用）。
const KATEX_TAG_ATTRS: &[(&str, &[&str])] = &[
    // span 的 style 用于公式元素垂直对齐与定位。
    ("span", &["style"]),
    // KaTeX SVG 矢量图（根号 / 矩阵竖线 / 括号 / 箭头等）必备属性。
    (
        "svg",
        &[
            "xmlns",
            "width",
            "height",
            "viewbox",
            "preserveaspectratio",
            "style",
        ],
    ),
    ("path", &["d"]),
];

/// 文章正文策略：允许较完整的标签，外链添加 `noopener noreferrer`。
static ARTICLE_CONFIG: LazyLock<SanitizerConfig> = LazyLock::new(|| {
    let mut extra: Vec<(&'static str, &'static [&'static str])> = vec![
        ("img", &["data-src", "style"]),
        // input 仅放行 checkbox 必备属性；type 的具体取值由 element_handler 强校验为 checkbox。
        ("input", &["type", "checked", "disabled"]),
        // pre 上的可运行代码块标记：data-runnable / data-lang / data-overrides / data-source。
        (
            "pre",
            &[
                "data-runnable",
                "data-lang",
                "data-overrides",
                "data-source",
            ],
        ),
    ];
    extra.extend_from_slice(KATEX_TAG_ATTRS);
    SanitizerConfig::with_attrs(
        &DEFAULT_ALLOWED_TAGS,
        &[
            "class",
            "aria-hidden",
            "aria-label",
            "aria-labelledby",
            "id",
            "role",
            "accesskey",
        ],
        &extra,
        "noopener noreferrer",
    )
});

/// 评论策略：移除折叠块，保留图片（src 受 URL 安全校验），外链添加 `nofollow noopener`。
static COMMENT_CONFIG: LazyLock<SanitizerConfig> = LazyLock::new(|| {
    SanitizerConfig::with_attrs(
        &COMMENT_ALLOWED_TAGS,
        &["class", "aria-hidden", "aria-label", "role", "accesskey"],
        KATEX_TAG_ATTRS,
        "nofollow noopener",
    )
});

/// 文章正文 HTML 清理：允许较完整的标签，禁用 data URI，外链添加 `noopener noreferrer`。
pub fn clean_html(input: &str) -> String {
    sanitize(input, &ARTICLE_CONFIG)
}

/// 评论 HTML 清理：移除折叠块，保留图片（src 受 URL 安全校验），禁用 data URI，外链添加 `nofollow noopener`。
pub fn clean_comment_html(input: &str) -> String {
    sanitize(input, &COMMENT_CONFIG)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sanitized(
        clean: fn(&str) -> String,
        case: &str,
        input: &str,
        must: &[&str],
        must_not: &[&str],
    ) {
        let out = clean(input);
        let lower = out.to_lowercase();
        for needle in must {
            assert!(
                out.contains(needle),
                "case {case}: 缺少 {needle}, got: {out}"
            );
        }
        for forbidden in must_not {
            assert!(
                !lower.contains(&forbidden.to_lowercase()),
                "case {case}: 不应包含 {forbidden}, input: {input}, got: {out}"
            );
        }
    }

    #[test]
    fn clean_html_exact_cases() {
        let cases = [
            ("safe_p", "<p>safe</p>", "<p>safe</p>"),
            (
                "safe_strong",
                "<p><strong>bold</strong></p>",
                "<p><strong>bold</strong></p>",
            ),
            (
                "strip_script_style",
                "<script>alert(1)</script><style>.x{}</style><p>ok</p>",
                "<p>ok</p>",
            ),
            (
                "heading_id_class",
                r#"<h1 id="toc" class="title">x</h1>"#,
                r#"<h1 id="toc" class="title">x</h1>"#,
            ),
            (
                "p_id_class",
                r#"<p id="note" class="hint">x</p>"#,
                r#"<p id="note" class="hint">x</p>"#,
            ),
            (
                "js_href",
                r#"<a href="javascript:alert(1)">x</a>"#,
                r#"<a rel="noopener noreferrer">x</a>"#,
            ),
            (
                "vbs_href",
                r#"<a href="vbscript:msgbox">x</a>"#,
                r#"<a rel="noopener noreferrer">x</a>"#,
            ),
            (
                "unknown_tag_keeps_text",
                "<custom>keep me</custom>",
                "keep me",
            ),
        ];
        for (case, input, expected) in cases {
            assert_eq!(clean_html(input), expected, "case: {case}");
        }
    }

    #[test]
    fn clean_comment_html_cases() {
        for (case, input, expected) in [
            (
                "details_summary",
                "<details><summary>sum</summary>body</details>",
                "sumbody",
            ),
            (
                "data_uri_link",
                r#"<a href="data:text/html,hi">x</a>"#,
                r#"<a rel="nofollow noopener">x</a>"#,
            ),
        ] {
            assert_eq!(clean_comment_html(input), expected, "case: {case}");
        }

        let rule_cases: &[(&str, &str, &[&str], &[&str])] = &[
            (
                "safe_relative_img",
                r#"<img src="/uploads/2026/08/a.webp" alt="截图">"#,
                &["<img", r#"src="/uploads/2026/08/a.webp""#, r#"alt="截图""#],
                &[],
            ),
            (
                "safe_https_img",
                r#"<img src="https://example.com/a.png" alt="x">"#,
                &[r#"src="https://example.com/a.png""#],
                &[],
            ),
            (
                "unsafe_img_js",
                r#"<img src="javascript:alert(1)">"#,
                &[],
                &["javascript:", "data:image", "onerror"],
            ),
            (
                "unsafe_img_data",
                r#"<img src="data:image/png;base64,iVBORw0KGgo=">"#,
                &[],
                &["javascript:", "data:image", "onerror"],
            ),
            (
                "unsafe_img_onerror",
                r#"<img src="x" onerror="alert(1)">"#,
                &[],
                &["javascript:", "data:image", "onerror"],
            ),
            (
                "strip_input",
                r#"<input type="checkbox" checked>"#,
                &[],
                &["input"],
            ),
            (
                "strip_onclick",
                r#"<p onclick="alert(1)">x</p>"#,
                &[],
                &["onclick"],
            ),
        ];
        for &(case, input, must, must_not) in rule_cases {
            assert_sanitized(clean_comment_html, case, input, must, must_not);
        }
    }

    #[test]
    fn katex_svg_and_path_preserved() {
        let katex_html = crate::api::katex::render_display("\\sqrt{\\pi}");
        let cleaned = clean_html(&katex_html);
        for needle in ["<svg", "<path", "d="] {
            assert!(cleaned.contains(needle), "clean_html 缺少 {needle}");
        }
        assert!(
            cleaned.contains("viewBox=") || cleaned.contains("viewbox="),
            "clean_html 应保留 viewBox"
        );
        let comment_cleaned = clean_comment_html(&katex_html);
        assert!(comment_cleaned.contains("<svg") && comment_cleaned.contains("<path"));
    }

    #[test]
    fn is_safe_url_cases() {
        let schemes = &*DEFAULT_ALLOWED_SCHEMES;
        let cases = [
            ("https", "https://example.com", false, true),
            ("http", "http://example.com", false, true),
            ("https_upper", "HTTPS://example.com", false, true),
            ("mailto", "mailto:user@example.com", false, true),
            ("tel", "tel:+8613800138000", false, true),
            ("ftp", "ftp://example.com/file", false, true),
            ("relative_path", "/path/to/page", false, true),
            ("fragment", "#section", false, true),
            ("empty", "", false, true),
            ("whitespace_only", "   ", false, true),
            ("javascript", "javascript:alert(1)", false, false),
            ("javascript_upper", "JAVASCRIPT:alert(1)", false, false),
            ("vbscript", "vbscript:msgbox", false, false),
            ("scheme_with_tab", "java\tscript:alert(1)", false, false),
            ("file_scheme", "file:///etc/passwd", false, false),
            ("blob_scheme", "blob:https://example.com/abc", false, false),
            ("about_blank", "about:blank", false, false),
            ("custom_scheme", "custom-app://open", false, false),
            (
                "data_png_allowed",
                "data:image/png;base64,iVBOR",
                true,
                true,
            ),
            (
                "data_png_pad_allowed",
                "data:image/png;base64,iVBOR=",
                true,
                true,
            ),
            // SVG data URI 在 flag=true 时放行（已知风险点），文章/评论默认 flag=false 已封堵。
            (
                "data_svg_b64_allowed",
                "data:image/svg+xml;base64,PHN2Zz4=",
                true,
                true,
            ),
            (
                "data_svg_raw_allowed",
                "data:image/svg+xml,<svg></svg>",
                true,
                true,
            ),
            (
                "data_png_blocked",
                "data:image/png;base64,iVBOR",
                false,
                false,
            ),
            (
                "data_svg_blocked",
                "data:image/svg+xml,<svg><script>alert(1)</script></svg>",
                false,
                false,
            ),
            (
                "data_html_blocked_even_if_true",
                "data:text/html,<script>alert(1)</script>",
                true,
                false,
            ),
            (
                "data_js_blocked_even_if_true",
                "data:application/javascript,alert(1)",
                true,
                false,
            ),
        ];
        for (case, url, allow_data, expected) in cases {
            assert_eq!(
                is_safe_url(url, schemes, allow_data),
                expected,
                "case {case}: url={url:?}, allow_data={allow_data}"
            );
        }
    }

    #[test]
    fn clean_html_whitelist_and_xss_cases() {
        let cases: &[(&str, &str, &[&str], &[&str])] = &[
            (
                "blur_img_attrs",
                r#"<span class="blur-img" style="--ar:16/9"><img class="blur-img-placeholder" src="/uploads/x.webp?w=20" alt="t"><img class="blur-img-full" data-src="/uploads/x.webp?w=800" alt="t"></span>"#,
                &["data-src", "blur-img-placeholder", "--ar"],
                &[],
            ),
            (
                "task_list_checkbox",
                "<ul>\n<li><input disabled=\"\" type=\"checkbox\"/> 未完成</li>\n<li><input disabled=\"\" type=\"checkbox\" checked=\"\"/> 已完成</li>\n</ul>",
                &["<input", r#"type="checkbox""#, "checked", "disabled"],
                &[],
            ),
            (
                "input_type_image_rejected",
                r#"<ul><li><input type="image" src="https://evil.example/x.png">文本</li></ul>"#,
                &["文本"],
                &["input", "evil.example"],
            ),
            ("input_type_text_rejected", r#"<input type="text">"#, &[], &["input"]),
            ("input_without_type_removed", "<input checked>", &[], &["input"]),
            (
                "runnable_pre_data_attrs",
                r#"<pre data-runnable="true" data-lang="python" data-overrides="{&quot;timeout_secs&quot;:10}"><code class="language-python">print(1)</code></pre>"#,
                &[r#"data-runnable="true""#, r#"data-lang="python""#, "data-overrides="],
                &[],
            ),
            (
                "pre_strips_unknown_data_attr",
                r#"<pre data-runnable="true" data-evil="x"><code>x</code></pre>"#,
                &["data-runnable"],
                &["data-evil"],
            ),
            (
                "script_tag_and_content",
                "<p>hi</p><script>alert(1)</script><p>bye</p>",
                &["hi", "bye"],
                &["script", "alert"],
            ),
            (
                "style_tag_and_content",
                "<style>body{background:url(javascript:alert(1))}</style><p>x</p>",
                &[],
                &["style", "javascript"],
            ),
            (
                "svg_strips_unsafe_attrs",
                r#"<svg src="javascript:alert(1)" onload="alert(2)"></svg>"#,
                &[],
                &["javascript", "onload"],
            ),
            (
                "article_blocks_data_uri",
                r#"<img src="data:image/png;base64,iVBORw0KGgo=처리">"#,
                &[],
                &["data:image/png"],
            ),
        ];
        for &(case, input, must, must_not) in cases {
            assert_sanitized(clean_html, case, input, must, must_not);
        }

        // 事件处理器属性（含大小写混淆）必须剥离。
        let event_cases = [
            r#"<img src="x" onerror="alert(1)">"#,
            r#"<img src=x onerror=alert(1)>"#,
            r#"<body onload="alert(1)">"#,
            r#"<div onclick="alert(1)">x</div>"#,
            r#"<a href="/x" onmouseover="alert(1)">x</a>"#,
            r#"<svg onload="alert(1)"></svg>"#,
            r#"<img src="x" OnErRoR="alert(1)">"#,
            r#"<img src="x" ONERROR="alert(1)">"#,
            r#"<img src="x" OnError="alert(1)">"#,
            r#"<img src="x" OnorError="alert(1)">"#,
        ];
        for input in event_cases {
            assert_sanitized(
                clean_html,
                "event_handler",
                input,
                &[],
                &["onerror", "onload", "onclick", "onmouseover", "onorerror"],
            );
        }

        // 非白名单危险标签整体移除。
        for tag in ["iframe", "object", "embed", "form", "math", "base", "meta"] {
            let input = format!("<{tag} src=\"javascript:alert(1)\"></{tag}>");
            assert_sanitized(clean_html, tag, &input, &[], &[&format!("<{tag}")]);
        }

        // 危险 URL scheme（含 HTML 实体编码绕过）必须剥离。
        for input in [
            r#"<a href="javascript:alert(1)">x</a>"#,
            r#"<a href="vbscript:msgbox(1)">x</a>"#,
            r#"<img src="javascript:alert(1)">"#,
            r#"<a href="&#106;avascript:alert(1)">x</a>"#,
            r#"<a href="java&#115;cript:alert(1)">x</a>"#,
        ] {
            assert_sanitized(
                clean_html,
                "dangerous_scheme",
                input,
                &[],
                &["javascript:", "vbscript:"],
            );
        }

        // HTML5 RCDATA/RAWTEXT/PlainText 原始文本容器必须连同内容整块删除，禁止解包放出活体 XSS。
        for payload in [
            "<xmp><script>alert(1)</script></xmp>",
            "<textarea><img src=x onerror=alert(1)></textarea>",
            "<title><script>alert(1)</script></title>",
            "<iframe><img src=x onerror=alert(1)></iframe>",
            "<noembed><script>alert(1)</script></noembed>",
            "<noframes><script>alert(1)</script></noframes>",
            "<noscript><img src=x onerror=alert(1)></noscript>",
            "<plaintext><script>alert(1)</script>",
        ] {
            assert_sanitized(
                clean_comment_html,
                "rcdata_rawtext_xss",
                payload,
                &[],
                &["<script", "onerror", "alert(1)"],
            );
            assert_sanitized(
                clean_html,
                "rcdata_rawtext_xss_article",
                payload,
                &[],
                &["<script", "onerror", "alert(1)"],
            );
        }

        // 内联样式剥离点击劫持与外链追踪，同时保留 KaTeX 排版与 blur-img 比例变量。
        assert_sanitized(
            clean_comment_html,
            "comment_css_overlay",
            r#"<a href="https://evil.test"><span style="position:fixed;inset:0;z-index:99999;background:url(https://evil.test/p)"></span></a>"#,
            &["<span", "</span>"],
            &["position", "inset", "z-index", "background", "url("],
        );
        assert_sanitized(
            clean_html,
            "relative_url_with_colon",
            r#"<a href="/notes/2026:intro">ok</a><a href="//evil.test/x">bad</a>"#,
            &[r#"href="/notes/2026:intro""#],
            &["//evil.test"],
        );
    }
}
