//! 评论 Markdown 渲染与 HTML 清洗。
//!
//! 对评论内容做轻量 Markdown 解析，限制标签白名单并转义危险字符。

#[derive(serde::Deserialize)]
struct StickerPack {
    id: String,
    count: u16,
    animated: bool,
}

static STICKER_PACKS: std::sync::LazyLock<Vec<StickerPack>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../public/images/stickers/manifest.json"
    ))
    .expect("评论表情清单格式错误")
});

fn sticker_pack(src: &str) -> Option<&'static StickerPack> {
    let (id, file) = src.strip_prefix("/images/stickers/")?.split_once('/')?;
    let number = file.strip_suffix(".webp")?;
    if number.len() != 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index: u16 = number.parse().ok()?;
    STICKER_PACKS
        .iter()
        .find(|pack| pack.id == id && (1..=pack.count).contains(&index))
}

fn mark_comment_stickers(html: String) -> String {
    if !html.contains("/images/stickers/") {
        return html;
    }
    let settings = lol_html::RewriteStrSettings::new().append_element_content_handler(
        lol_html::element!("img[src]", |image| {
            let Some(src) = image.get_attribute("src") else {
                return Ok(());
            };
            let Some(pack) = sticker_pack(&src) else {
                return Ok(());
            };
            image.set_attribute("data-comment-sticker", "")?;
            image.set_attribute("width", "48")?;
            image.set_attribute("height", "48")?;
            image.set_attribute("loading", "lazy")?;
            image.set_attribute("decoding", "async")?;
            if pack.animated {
                let base = src.strip_suffix(".webp").expect("已校验表情地址");
                image.set_attribute("data-sticker-motion", &format!("{base}.motion.webp"))?;
            }
            Ok(())
        }),
    );
    lol_html::rewrite_str(&html, settings).unwrap_or(html)
}

/// 清洗评论 HTML，移除危险标签与属性。
///
/// 实际委托给 `crate::api::sanitizer::clean_comment_html` 实现。
pub(crate) fn clean_comment_html(input: &str) -> String {
    crate::api::sanitizer::clean_comment_html(input)
}

/// 将评论 Markdown 渲染为安全的 HTML。
///
/// 支持表格与删除线；标题统一渲染为 `<strong>` 以避免层级混乱；
/// 代码块若指定语言则调用服务端高亮，否则转义 HTML；
/// 最终调用 `clean_comment_html` 过滤危险内容。
pub fn render_comment_markdown(md: &str) -> String {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Tag, TagEnd};

    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
    let parser = pulldown_cmark::Parser::new_ext(md, opts);

    let mut events: Vec<Event> = Vec::new();
    let mut in_codeblock = false;
    let mut code_lang: Option<String> = None;
    let mut code_buffer = String::new();

    // 逐事件处理 Markdown AST，转换标题并收集代码块内容。
    for event in parser {
        match event {
            Event::InlineMath(tex) => {
                // 内联公式直接渲染成 HTML 注入事件流（评论不使用块级段落包裹）。
                let html = crate::api::katex::render_inline(&tex);
                events.push(Event::Html(html.into()));
            }
            Event::DisplayMath(tex) => {
                // 评论里的块级公式：KaTeX 输出本身已含 .katex-display 居中样式，
                // 无需额外 <p>（评论渲染较紧凑，避免引入多余段间距）。
                let html = crate::api::katex::render_display(&tex);
                events.push(Event::Html(html.into()));
            }
            Event::Start(Tag::Heading { .. }) => {
                // 评论中不保留标题层级，统一加粗。
                events.push(Event::Start(Tag::Strong));
            }
            Event::End(TagEnd::Heading(_)) => {
                events.push(Event::End(TagEnd::Strong));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_codeblock = true;
                code_lang = match kind {
                    CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
                    _ => None,
                };
                code_buffer.clear();
            }
            Event::Text(text) if in_codeblock => {
                code_buffer.push_str(&text);
            }
            Event::End(TagEnd::CodeBlock) => {
                // 根据是否有语言信息决定高亮或转义。
                let html = if let Some(ref lang) = code_lang {
                    let highlighted =
                        crate::highlight::server::highlight_code(&code_buffer, Some(lang));
                    format!("<pre><code>{}</code></pre>", highlighted)
                } else {
                    format!(
                        "<pre><code>{}</code></pre>",
                        crate::utils::html::escape_html(&code_buffer)
                    )
                };
                events.push(Event::Html(html.into()));
                in_codeblock = false;
            }
            _ if !in_codeblock => {
                events.push(event);
            }
            _ => {}
        }
    }

    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events.into_iter());
    mark_comment_stickers(clean_comment_html(&html))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_registered_stickers_get_display_attributes() {
        let html = render_comment_markdown(concat!(
            "前![Neko 090](/images/stickers/neko-emotes-hd/090.webp)后\n\n",
            "![月薪喵一 064](/images/stickers/yuexinmiao-1/064.webp)\n\n",
            "![缺失](/images/stickers/yuexinmiao-1/065.webp)\n\n",
            "![外站](https://example.org/images/stickers/yuexinmiao-1/064.webp)\n\n",
            "<img src=\"/images/photo.webp\" data-comment-sticker data-sticker-motion=\"/wrong.webp\">",
        ));
        assert_eq!(html.matches("data-comment-sticker").count(), 2);
        assert_eq!(html.matches("data-sticker-motion").count(), 1);
        assert!(html.contains("/images/stickers/yuexinmiao-1/064.motion.webp"));
        assert!(html.contains("loading=\"lazy\""));
        assert!(!html.contains("/wrong.webp"));
    }

    #[test]
    fn animated_stickers_loop_forever() {
        // ffmpeg 的 WebP 封装默认只播放一次，动图表情需在 ANIM 块写入 0（无限循环）。
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/public/images/stickers");
        for pack in STICKER_PACKS.iter().filter(|pack| pack.animated) {
            for index in 1..=pack.count {
                let path = format!("{root}/{}/{index:03}.motion.webp", pack.id);
                let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
                assert!(
                    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                    "{path}"
                );
                let mut pos = 12;
                let loop_count = loop {
                    let header = bytes
                        .get(pos..pos + 8)
                        .unwrap_or_else(|| panic!("{path} 缺少 ANIM 块"));
                    let size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
                    if &header[..4] == b"ANIM" {
                        break u16::from_le_bytes([bytes[pos + 12], bytes[pos + 13]]);
                    }
                    pos += 8 + size + (size & 1);
                };
                assert_eq!(loop_count, 0, "{path} 的循环次数应为 0");
            }
        }
    }

    #[test]
    fn render_comment_markdown_features_and_sanitization() {
        assert!(render_comment_markdown("").is_empty());

        for md in [
            "# H1",
            "## H2",
            "### H3",
            "#### H4",
            "##### H5",
            "###### H6",
        ] {
            let out = render_comment_markdown(md);
            assert!(out.contains("<strong>"), "heading not converted: {md}");
        }

        // (input, must_contain, must_not_contain)
        let cases: &[(&str, &[&str], &[&str])] = &[
            (
                "## Hello World",
                &["<strong>Hello World</strong>"],
                &["<h2>"],
            ),
            (
                "## Using `foo()`",
                &["<strong>", "<code>foo()</code>"],
                &["<h2>"],
            ),
            ("Hello **world**", &["<strong>world</strong>"], &[]),
            ("```rust\nfn main() {}\n```", &["<pre><code>", "main"], &[]),
            ("```\nplain text\n```", &["<pre><code>", "plain text"], &[]),
            (
                "```\n<div>alert('xss')</div>\n```",
                &["&lt;div&gt;"],
                &["<div>"],
            ),
            ("```\n&amp;\n```", &["&amp;amp;"], &[]),
            ("<script>alert('xss')</script>", &[], &["script"]),
            (
                "![截图](/uploads/2026/08/a.webp)",
                &["<img", r#"src="/uploads/2026/08/a.webp""#, r#"alt="截图""#],
                &[],
            ),
            (
                "![alt](https://example.com/img.png)",
                &[r#"src="https://example.com/img.png""#],
                &[],
            ),
            ("![x](javascript:alert(1))", &[], &["javascript:"]),
            (
                "[link](https://example.com)",
                &["nofollow", "noopener"],
                &[],
            ),
            ("[click](javascript:alert(1))", &["click"], &["javascript:"]),
            (
                "<div onerror=\"alert(1)\">text</div>",
                &["text"],
                &["onerror"],
            ),
            (
                "[click](data:text/html,<script>alert(1)</script>)",
                &["click"],
                &["data:"],
            ),
            ("<div id=\"test\">text</div>", &[], &["id="]),
            ("| a | b |\n|---|---|\n| 1 | 2 |", &["<table>"], &[]),
            ("~~deleted~~", &["<del>deleted</del>"], &[]),
            ("Use `println!` to print", &["<code>println!</code>"], &[]),
            (
                "方程 $a^2 + b^2 = c^2$ 是勾股定理",
                &["katex", "方程", "勾股定理"],
                &[],
            ),
            ("$$\\int_0^1 x\\,dx$$", &["katex-display"], &[]),
            // KaTeX 内联 style（垂直对齐）必须保留。
            ("$x^2$", &["style=\""], &[]),
        ];

        for &(md, must_have, must_omit) in cases {
            let out = render_comment_markdown(md);
            for needle in must_have {
                assert!(out.contains(needle), "{md:?} 应包含 {needle:?}: {out}");
            }
            for needle in must_omit {
                assert!(!out.contains(needle), "{md:?} 不得包含 {needle:?}: {out}");
            }
        }
    }

    #[test]
    fn clean_comment_html_strips_disallowed_tags_and_uris() {
        let details =
            clean_comment_html("<details><summary>Click</summary><p>Content</p></details>");
        assert!(!details.contains("details") && !details.contains("summary"));

        let data_uri =
            clean_comment_html("<a href=\"data:text/html,<script>alert(1)</script>\">click</a>");
        assert!(!data_uri.contains("data:"));
    }
}
