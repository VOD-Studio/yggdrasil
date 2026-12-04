//! 标题：层级映射、锚点 slug 与目录（TOC）HTML。

use std::collections::{HashMap, HashSet};

/// 将标题纯文本转义，用于安全地拼进 TOC 的 `aria-label="..."` 与 `<a>` 正文。
///
/// 复用 `utils::html::escape_html`（转义 `& < > " '`），避免在仓库内
/// 维护第二份转义实现。原先用 `clean_html` 处理属性上下文会漏掉 `"`，标题形如
/// `" onmouseover="alert(1)` 会越出属性边界。
fn escape_heading_text(s: &str) -> String {
    crate::utils::html::escape_html(s)
}

/// 根据 Markdown 标题层级返回对应的 HTML 标签名。
pub(super) fn heading_tag(level: pulldown_cmark::HeadingLevel) -> &'static str {
    match level {
        pulldown_cmark::HeadingLevel::H1 => "h1",
        pulldown_cmark::HeadingLevel::H2 => "h2",
        pulldown_cmark::HeadingLevel::H3 => "h3",
        pulldown_cmark::HeadingLevel::H4 => "h4",
        pulldown_cmark::HeadingLevel::H5 => "h5",
        pulldown_cmark::HeadingLevel::H6 => "h6",
    }
}

/// Markdown 标题层级转数字（H1 → 1 … H6 → 6），供 TOC 层级比较。
pub(super) fn heading_level(level: pulldown_cmark::HeadingLevel) -> u8 {
    match level {
        pulldown_cmark::HeadingLevel::H1 => 1,
        pulldown_cmark::HeadingLevel::H2 => 2,
        pulldown_cmark::HeadingLevel::H3 => 3,
        pulldown_cmark::HeadingLevel::H4 => 4,
        pulldown_cmark::HeadingLevel::H5 => 5,
        pulldown_cmark::HeadingLevel::H6 => 6,
    }
}

struct TocNode<'a> {
    level: u8,
    text: &'a str,
    id: &'a str,
    children: Vec<TocNode<'a>>,
}

fn write_toc_list(html: &mut String, nodes: &[TocNode<'_>]) {
    use std::fmt::Write as _;

    if nodes.is_empty() {
        return;
    }
    html.push_str("<ul>");
    for node in nodes {
        // 标题 text 是 pulldown-cmark 收集的纯文本（Text/Code 字面字符），不是 HTML 片段，
        // 因此正文与属性两处都走 escape_heading_text（转义 & < > " '）。原先用 clean_html
        // 处理属性上下文会漏掉 `"`，标题中的双引号会越出 aria-label 边界。
        let escaped_text = escape_heading_text(node.text);
        let _ = write!(
            html,
            "<li><a href=\"#{}\" aria-label=\"{escaped_text}\">{escaped_text}</a>",
            node.id
        );
        write_toc_list(html, &node.children);
        html.push_str("</li>");
    }
    html.push_str("</ul>");
}

/// 根据标题层级生成合法平衡的嵌套目录 HTML。
///
/// 通过虚拟根节点（`level = 0`）构造目录树再递归输出，无论出现跳级（如 H2 → H4）
/// 还是后续标题浅于首标题（如 H3 → H2），都保证嵌套合法且标签严格配对。
pub(super) fn generate_toc_html(headings: &[(u8, String, String)]) -> String {
    if headings.is_empty() {
        return String::new();
    }

    let mut stack = vec![TocNode {
        level: 0,
        text: "",
        id: "",
        children: Vec::new(),
    }];

    for (level, text, id) in headings {
        let level = *level;
        while stack.len() > 1 && stack.last().is_some_and(|top| top.level >= level) {
            let finished = stack.pop().expect("stack.len() > 1");
            stack
                .last_mut()
                .expect("virtual root always present")
                .children
                .push(finished);
        }
        stack.push(TocNode {
            level,
            text,
            id,
            children: Vec::new(),
        });
    }

    while stack.len() > 1 {
        let finished = stack.pop().expect("stack.len() > 1");
        stack
            .last_mut()
            .expect("virtual root always present")
            .children
            .push(finished);
    }

    // TOC 大小按标题数估算（每个 li+a 约 64 字节起），避免 String::new 的多次 realloc。
    let mut html = String::with_capacity(headings.len() * 64 + 16);
    write_toc_list(&mut html, &stack[0].children);
    html
}

/// 将标题文本转换为可用于锚点的 slug。
///
/// 汉字转无声调拼音（每字成词，用 `-` 分隔），与 [`crate::api::slug::slugify`]
/// 保持一致；ASCII 字母数字保留，其余字符作为词分隔。结果为空时回退 `heading`。
///
/// 与 `slugify` 有意不合并：这里保留非 ASCII 字母数字（如 `é`、假名）并做 Unicode
/// 小写、`_` 视为分隔符、不截断；改动任一规则都会改变已发布文章的标题锚点。
pub(super) fn slugify_heading(text: &str) -> String {
    use pinyin::ToPinyin;

    let mut slug = String::new();
    let mut prev_dash = true;

    for c in text.to_lowercase().chars() {
        // 汉字优先转拼音；非汉字（含 ascii）返回 None。
        // 每个汉字成词，拼音后补 `-` 与后续内容分隔（连续汉字也会被分开）。
        if let Some(py) = c.to_pinyin() {
            slug.push_str(py.plain());
            slug.push('-');
            prev_dash = true;
        } else if c.is_alphanumeric() {
            slug.push(c);
            prev_dash = false;
        } else if !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }

    if slug.ends_with('-') {
        slug.pop();
    }

    if slug.is_empty() {
        slug.push_str("heading");
    }

    slug
}

/// 为一篇文档内的标题分配唯一锚点。
#[derive(Default)]
pub(super) struct HeadingIds {
    used: HashSet<String>,
    next_suffix: HashMap<String, usize>,
}

impl HeadingIds {
    /// 重复时依次追加 `-1`、`-2`…，继续跳过其他标题已占用的锚点。
    pub(super) fn assign(&mut self, text: &str) -> String {
        let base = slugify_heading(text);
        if self.used.insert(base.clone()) {
            return base;
        }

        // 已试过的后缀都在 used 中，之后只需从下一个后缀开始查找。
        let next = self.next_suffix.entry(base.clone()).or_insert(1);
        loop {
            let candidate = format!("{base}-{next}");
            *next += 1;
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_heading_simple() {
        assert_eq!(slugify_heading("Hello World"), "hello-world");
    }

    #[test]
    fn slugify_heading_special_chars() {
        assert_eq!(slugify_heading("What's new? (2024)"), "what-s-new-2024");
    }

    #[test]
    fn slugify_heading_chinese() {
        // 汉字逐字转拼音，用 `-` 分隔。
        assert_eq!(slugify_heading("你好世界"), "ni-hao-shi-jie");
    }

    #[test]
    fn slugify_heading_mixed_chinese_ascii() {
        // Rust 入门指南 → rust + ru-men-zhi-nan，词之间用 `-` 分隔。
        assert_eq!(slugify_heading("Rust 入门指南"), "rust-ru-men-zhi-nan");
    }

    #[test]
    fn slugify_heading_collapses_dashes() {
        assert_eq!(slugify_heading("a--b"), "a-b");
    }

    #[test]
    fn slugify_heading_strips_trailing_dash() {
        assert_eq!(slugify_heading("hello!"), "hello");
    }

    #[test]
    fn slugify_heading_empty_returns_heading() {
        assert_eq!(slugify_heading(""), "heading");
    }

    #[test]
    fn unique_heading_slug_suffixes_collisions() {
        let mut anchors = HeadingIds::default();
        let ids = ["Intro", "Intro", "Intro!", "Intro 1", "Intro 3", "Intro"]
            .map(|title| anchors.assign(title));
        // 重复标题、仅标点不同的标题、恰好撞上后缀的标题都得到不同锚点。
        assert_eq!(
            ids,
            [
                "intro",
                "intro-1",
                "intro-2",
                "intro-1-1",
                "intro-3",
                "intro-4"
            ]
        );
    }

    #[test]
    fn generate_toc_html_empty() {
        assert_eq!(generate_toc_html(&[]), "");
    }

    #[test]
    fn generate_toc_html_single_heading() {
        let headings = vec![(2u8, "Title".to_string(), "title".to_string())];
        let html = generate_toc_html(&headings);
        assert!(html.contains("href=\"#title\""));
        assert!(html.contains("<ul>"));
        assert!(html.contains("</ul>"));
    }

    #[test]
    fn generate_toc_html_nested() {
        let headings = vec![
            (2u8, "Chapter".to_string(), "chapter".to_string()),
            (3u8, "Section".to_string(), "section".to_string()),
        ];
        let html = generate_toc_html(&headings);
        assert!(html.contains("href=\"#chapter\""));
        assert!(html.contains("href=\"#section\""));
        let ul_count = html.matches("<ul>").count();
        assert_eq!(ul_count, 2);
    }

    #[test]
    fn generate_toc_html_escapes_quote_in_attr() {
        // 标题中的双引号不得越出 aria-label 属性边界。
        let headings = vec![(
            2u8,
            "\" onmouseover=\"alert(1)".to_string(),
            "heading".to_string(),
        )];
        let html = generate_toc_html(&headings);
        // aria-label 中的双引号被转义为 &quot;，无法越出属性边界注入新属性。
        assert!(
            html.contains("aria-label=\"&quot; onmouseover=&quot;alert(1)\""),
            "aria-label 应转义内部双引号，got: {html}"
        );
        // 关键：不得出现「未被引号包裹、可被解析为真实属性」的 onmouseover= 片段。
        // 正文中作为纯文本出现 "onmouseover" 字符串是安全的（无 < 或属性结构）。
        let attr_injection = "\" onmouseover=\"";
        let injected = html.matches(attr_injection).count();
        // 原始输入里有 1 个裸双引号起头；转义后该模式不应再作为属性边界出现。
        // 注意 aria-label 内部的双引号已变成 &quot;，因此裸的 `" onmouseover="` 不应存在。
        assert_eq!(
            injected, 0,
            "不应存在未转义的属性边界 `\" onmouseover=\"`，got: {html}"
        );
    }

    #[test]
    fn generate_toc_html_escapes_ampersand_in_attr() {
        let headings = vec![(2u8, "A & B".to_string(), "heading".to_string())];
        let html = generate_toc_html(&headings);
        assert!(
            html.contains("aria-label=\"A &amp; B\""),
            "& 应在属性中转义，got: {html}"
        );
    }

    #[test]
    fn generate_toc_html_escapes_less_than_in_attr() {
        // `<` 在属性与正文中都应被转义，避免被误解析为标签起始。
        let headings = vec![(2u8, "a < b".to_string(), "heading".to_string())];
        let html = generate_toc_html(&headings);
        assert!(
            html.contains("aria-label=\"a &lt; b\""),
            "< 应在属性中转义，got: {html}"
        );
        assert!(!html.contains("a < b"));
    }

    fn assert_valid_toc_structure(html: &str) {
        let mut stack: Vec<&str> = Vec::new();
        let mut rest = html;
        while let Some(start) = rest.find('<') {
            let end = rest[start..].find('>').expect("unclosed tag") + start;
            let tag = &rest[start + 1..end];
            if tag == "ul" {
                assert!(
                    stack.is_empty() || stack.last() == Some(&"li"),
                    "<ul> 只能作为根元素或位于 <li> 内，got: {html}"
                );
                stack.push("ul");
            } else if tag == "/ul" {
                assert_eq!(stack.pop(), Some("ul"), "不匹配的 </ul>，got: {html}");
            } else if tag == "li" {
                assert_eq!(
                    stack.last(),
                    Some(&"ul"),
                    "<li> 只能位于 <ul> 内，got: {html}"
                );
                stack.push("li");
            } else if tag == "/li" {
                assert_eq!(stack.pop(), Some("li"), "不匹配的 </li>，got: {html}");
            }
            rest = &rest[end + 1..];
        }
        assert!(stack.is_empty(), "未闭合标签 {stack:?}，got: {html}");
    }

    #[test]
    fn generate_toc_html_handles_skipped_and_shallower_levels_validly() {
        let skipped = vec![
            (2u8, "甲".to_string(), "a".to_string()),
            (4u8, "乙".to_string(), "b".to_string()),
        ];
        let html = generate_toc_html(&skipped);
        assert_eq!(
            html,
            "<ul><li><a href=\"#a\" aria-label=\"甲\">甲</a>\
             <ul><li><a href=\"#b\" aria-label=\"乙\">乙</a></li></ul></li></ul>"
        );
        assert_valid_toc_structure(&html);

        let mixed = vec![
            (3u8, "深".to_string(), "d".to_string()),
            (2u8, "浅".to_string(), "s".to_string()),
            (5u8, "跳".to_string(), "j".to_string()),
            (3u8, "回".to_string(), "r".to_string()),
            (1u8, "顶".to_string(), "t".to_string()),
        ];
        let mixed_html = generate_toc_html(&mixed);
        assert_valid_toc_structure(&mixed_html);
        assert_eq!(
            mixed_html,
            "<ul><li><a href=\"#d\" aria-label=\"深\">深</a></li>\
             <li><a href=\"#s\" aria-label=\"浅\">浅</a>\
             <ul><li><a href=\"#j\" aria-label=\"跳\">跳</a></li>\
             <li><a href=\"#r\" aria-label=\"回\">回</a></li></ul></li>\
             <li><a href=\"#t\" aria-label=\"顶\">顶</a></li></ul>"
        );
    }
}
