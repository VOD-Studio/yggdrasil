//! Markdown 渲染与目录生成。
//!
//! 使用 pulldown-cmark 解析 Markdown，两遍遍历事件：
//! - 第一遍收集标题与脚注引用顺序，生成目录 HTML 与脚注编号表；
//! - 第二遍产出正文 HTML：可信的高亮代码块、KaTeX 公式与 Mermaid SVG 先存入带随机 nonce
//!   的占位表（`OpaqueBlocks`），正文经 `/uploads/` blur-up 与表格容器后处理后统一走
//!   `clean_html` 消毒，最后单遍上下文安全替换回正文。

mod code_block;
mod footnote;
mod heading;
pub(crate) mod mermaid;
mod post_process;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// 对外暴露的 HTML 清理函数，委托给 sanitizer 模块。
pub(crate) fn clean_html(input: &str) -> String {
    crate::api::sanitizer::clean_html(input)
}

#[derive(Debug, Clone)]
/// Markdown 渲染结果。
pub struct RenderedContent {
    /// 清理后的正文 HTML。
    pub html: String,
    /// 目录 HTML（无标题时为空字符串）。
    pub toc_html: String,
}

/// 可信片段占位表（高亮代码块、KaTeX 公式、Mermaid SVG）。
///
/// 占位符含单次渲染随机 UUID nonce；回填时跟踪 HTML 标签状态，
/// 拒绝替换落入 `<...>` 属性上下文内的占位符，杜绝未闭合原始标签引发的属性逃逸。
pub(super) struct OpaqueBlocks {
    nonce: String,
    blocks: Vec<OpaqueItem>,
}

enum OpaqueItem {
    Owned(String),
    Shared(Arc<str>),
}

impl OpaqueItem {
    fn as_str(&self) -> &str {
        match self {
            Self::Owned(s) => s.as_str(),
            Self::Shared(s) => s,
        }
    }
}

impl OpaqueBlocks {
    pub(super) fn new() -> Self {
        Self {
            nonce: uuid::Uuid::new_v4().simple().to_string(),
            blocks: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn nonce(&self) -> &str {
        &self.nonce
    }

    fn push_owned(&mut self, html: String) -> String {
        let idx = self.blocks.len();
        self.blocks.push(OpaqueItem::Owned(html));
        format!("ygg-opaque-{}-{idx}-end", self.nonce)
    }

    pub(super) fn push_shared(&mut self, html: Arc<str>) -> String {
        let idx = self.blocks.len();
        self.blocks.push(OpaqueItem::Shared(html));
        format!("ygg-opaque-{}-{idx}-end", self.nonce)
    }

    fn push_owned_into(&mut self, target: &mut String, html: String) {
        let idx = self.blocks.len();
        self.blocks.push(OpaqueItem::Owned(html));
        let _ = write!(target, "ygg-opaque-{}-{idx}-end", self.nonce);
    }

    fn push_shared_into(&mut self, target: &mut String, html: Arc<str>) {
        let idx = self.blocks.len();
        self.blocks.push(OpaqueItem::Shared(html));
        let _ = write!(target, "ygg-opaque-{}-{idx}-end", self.nonce);
    }

    /// 把已 sanitize 的 HTML 中处于正文上下文的占位符一次性替换为可信片段。
    pub(super) fn substitute(self, html: String) -> String {
        if self.blocks.is_empty() {
            return html;
        }

        let prefix = format!("ygg-opaque-{}-", self.nonce);
        let extra_bytes: usize = self.blocks.iter().map(|b| b.as_str().len()).sum();
        let mut output = String::with_capacity(html.len() + extra_bytes);
        let mut pending: Vec<Option<OpaqueItem>> = self.blocks.into_iter().map(Some).collect();
        let bytes = html.as_bytes();
        let mut copied = 0usize;
        let mut scan_pos = 0usize;
        let mut in_tag = false;
        let mut quote: Option<u8> = None;

        for (start, _) in html.match_indices(&prefix) {
            // 更新 [scan_pos..start) 区间内的 HTML 标签/引号状态，
            // 保证不替换意外落入未闭合标签属性中的占位符。
            advance_tag_state(bytes, &mut scan_pos, start, &mut in_tag, &mut quote);
            if in_tag {
                continue;
            }
            let after_prefix = start + prefix.len();
            let suffix = &html[after_prefix..];
            let digit_len = suffix.bytes().take_while(u8::is_ascii_digit).count();
            let (digits, tail) = suffix.split_at(digit_len);
            if !tail.starts_with("-end") || (digits.len() > 1 && digits.starts_with('0')) {
                continue;
            }
            let Some(block) = digits
                .parse::<usize>()
                .ok()
                .and_then(|index| pending.get_mut(index))
                .and_then(Option::take)
            else {
                continue;
            };
            output.push_str(&html[copied..start]);
            output.push_str(block.as_str());
            copied = after_prefix + digit_len + "-end".len();
            scan_pos = copied;
        }
        output.push_str(&html[copied..]);
        output
    }
}

/// 沿已消毒 HTML 推进轻量级标签/属性引号状态机。
#[inline]
fn advance_tag_state(
    bytes: &[u8],
    pos: &mut usize,
    limit: usize,
    in_tag: &mut bool,
    quote: &mut Option<u8>,
) {
    let mut i = *pos;
    while i < limit {
        let b = bytes[i];
        if *in_tag {
            if let Some(q) = *quote {
                if b == q {
                    *quote = None;
                }
            } else {
                match b {
                    b'"' | b'\'' => *quote = Some(b),
                    b'>' => *in_tag = false,
                    _ => {}
                }
            }
        } else if b == b'<' {
            *in_tag = true;
            *quote = None;
        }
        i += 1;
    }
    *pos = limit;
}

/// 把累积的普通事件交给 pulldown-cmark 默认渲染器输出并清空批次（保留容量）。
fn flush_events(html: &mut String, events: &mut Vec<Event<'_>>) {
    if !events.is_empty() {
        pulldown_cmark::html::push_html(html, events.drain(..));
    }
}

/// 增强版 Markdown 渲染：生成 TOC、标题锚点与语法高亮代码块。
pub fn render_markdown_enhanced(md: &str) -> RenderedContent {
    render_events(parse_events(md), md.len())
}

/// 编辑器可能改动 Markdown 排版，却产出完全相同的事件。只在事件不同时比较实际 HTML。
pub(super) fn renders_identically(original: &str, roundtrip: &str) -> bool {
    if original == roundtrip {
        return true;
    }
    let original_events = parse_events(original);
    let roundtrip_events = parse_events(roundtrip);
    original_events == roundtrip_events
        || render_events(original_events, original.len()).html
            == render_events(roundtrip_events, roundtrip.len()).html
}

fn parse_events(md: &str) -> Vec<Event<'_>> {
    // 只解析一次，供目录和正文渲染两遍遍历复用。
    parser(md).collect()
}

fn parser(md: &str) -> Parser<'_> {
    // 脚注模式：pulldown-cmark 的 ENABLE_OLD_FOOTNOTES = (1<<9)|(1<<2)，它把
    // ENABLE_FOOTNOTES 的 bit 也打进了 OLD 的位掩码里。Options::all() 同时置两者，
    // 使 has_gfm_footnotes()（=ENABLE_FOOTNOTES && !ENABLE_OLD_FOOTNOTES）返回 false，
    // 走 OLD 模式（续行宽松、label 可含换行）。我们想要 GFM 模式（与 GitHub 一致、
    // 解析可控），所以不能简单地 remove(OLD)——那会连 ENABLE_FOOTNOTES 一起清掉。
    // 正确做法：先 remove(OLD)（清掉 bit 9 + bit 2），再 insert(ENABLE_FOOTNOTES)
    // 单独把 bit 2 加回，使 has_gfm_footnotes() = true。
    let mut opts = Options::all();
    opts.remove(Options::ENABLE_OLD_FOOTNOTES);
    opts.insert(Options::ENABLE_FOOTNOTES);

    Parser::new_ext(md, opts)
}

/// 将用于搜索结果的短片段转为纯文本，保留行内代码和代码块内容。
pub(crate) fn excerpt_text(md: &str) -> String {
    let mut text = String::with_capacity(md.len());
    for event in parser(md) {
        match event {
            Event::Text(value)
            | Event::Code(value)
            | Event::InlineMath(value)
            | Event::DisplayMath(value) => text.push_str(&value),
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::Item
                | TagEnd::TableCell,
            ) => text.push(' '),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_events(events: Vec<Event<'_>>, input_len: usize) -> RenderedContent {
    // 1. 第一遍：收集标题与脚注引用顺序。
    let mut headings: Vec<(u8, String, String)> = Vec::new();
    let mut current_heading: Option<(u8, String)> = None;
    let mut fn_refs: HashMap<String, usize> = HashMap::new();
    let mut fn_order: Vec<String> = Vec::new();
    let mut heading_ids = heading::HeadingIds::default();

    for event in &events {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                current_heading = Some((heading::heading_level(*level), String::new()));
            }
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => {
                if let Some((_, ref mut content)) = current_heading {
                    content.push_str(text);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((lvl, text)) = current_heading.take() {
                    let id = heading_ids.assign(&text);
                    headings.push((lvl, text, id));
                }
            }
            Event::FootnoteReference(name) => {
                let label = name.to_string();
                let count = fn_refs.entry(label.clone()).or_insert(0);
                *count += 1;
                if *count == 1 {
                    fn_order.push(label);
                }
            }
            _ => {}
        }
    }

    // 按 label 首次出现顺序分配显示编号（1-based）及去碰撞的 DOM id，
    // 防止不同 label（如 `a b` 与 `a-b`）经归一化后产生重复 DOM id。
    let fn_num: HashMap<&String, usize> = fn_order
        .iter()
        .enumerate()
        .map(|(i, label)| (label, i + 1))
        .collect();
    let mut used_fn_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut fn_id_map: HashMap<String, String> = HashMap::new();
    let mut assign_fn_id = |label: &str| -> String {
        if let Some(existing) = fn_id_map.get(label) {
            return existing.clone();
        }
        let base = footnote::footnote_id(label);
        let assigned = if used_fn_ids.insert(base.clone()) {
            base
        } else {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{base}-{suffix}");
                if used_fn_ids.insert(candidate.clone()) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        fn_id_map.insert(label.to_owned(), assigned.clone());
        assigned
    };
    for label in &fn_order {
        assign_fn_id(label);
    }

    // 2. 生成目录 HTML
    let toc_html = heading::generate_toc_html(&headings);

    // 3. 第二遍：生成 HTML，所有可信生成块（高亮代码、KaTeX、Mermaid）经占位表绕过二次消毒。
    let mut html = String::with_capacity(input_len * 2 + 256);
    let mut opaque = OpaqueBlocks::new();
    let mut mermaid_ordinal = 0usize;
    let mut heading_idx = 0;
    let mut in_heading = false;
    let mut in_codeblock = false;
    let mut code_lang: Option<String> = None;
    let mut code_runnable: Option<(String, String)> = None;
    let mut code_buffer = String::new();
    let mut non_heading_events: Vec<Event> = Vec::new();
    let mut fn_ref_seen: HashMap<String, usize> = HashMap::new();
    let mut fn_def_stack: Vec<String> = Vec::new();

    for event in events {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush_events(&mut html, &mut non_heading_events);
                in_heading = true;
                if heading_idx < headings.len() {
                    let (_, _, ref id) = headings[heading_idx];
                    let tag = heading::heading_tag(level);
                    let _ = write!(html, "<{tag} id=\"{id}\">");
                }
            }
            Event::End(TagEnd::Heading(level)) => {
                if heading_idx < headings.len() {
                    let (_, _, ref id) = headings[heading_idx];
                    let tag = heading::heading_tag(level);
                    let _ = write!(
                        html,
                        "<a class=\"anchor\" aria-hidden=\"true\" href=\"#{id}\">#</a></{tag}>"
                    );
                    heading_idx += 1;
                }
                in_heading = false;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_events(&mut html, &mut non_heading_events);
                in_codeblock = true;
                code_lang = match kind {
                    CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
                    _ => None,
                };
                code_runnable = code_lang.as_deref().and_then(code_block::runnable_attrs);
                code_buffer.clear();
            }
            Event::Text(text) if in_codeblock => {
                code_buffer.push_str(&text);
            }
            Event::End(TagEnd::CodeBlock) => {
                let info = code_lang.as_deref();
                if code_block::is_mermaid_fence(info) {
                    let ordinal = mermaid_ordinal;
                    mermaid_ordinal += 1;
                    match mermaid::render_diagram(&code_buffer, ordinal) {
                        Ok(inner) => {
                            html.push_str(r#"<figure class="mermaid-diagram">"#);
                            opaque.push_shared_into(&mut html, inner);
                            html.push_str("</figure>");
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "Mermaid 图表渲染失败");
                            html.push_str(r#"<pre class="mermaid-error"><code>"#);
                            html.push_str(&crate::utils::html::escape_html(&code_buffer));
                            html.push_str("</code></pre>");
                        }
                    }
                } else {
                    let mut block = String::with_capacity(code_buffer.len() * 2 + 64);
                    code_block::push_highlighted_code_block(
                        &mut block,
                        info,
                        code_runnable.take(),
                        &code_buffer,
                    );
                    opaque.push_owned_into(&mut html, block);
                }
                in_codeblock = false;
            }
            Event::InlineMath(tex) => {
                let rendered = crate::api::katex::render_cached(&tex, false);
                if in_heading {
                    opaque.push_shared_into(&mut html, rendered);
                } else {
                    let marker = opaque.push_shared(rendered);
                    non_heading_events.push(Event::InlineHtml(marker.into()));
                }
            }
            Event::DisplayMath(tex) => {
                let rendered = crate::api::katex::render_cached(&tex, true);
                let mut wrapped = String::with_capacity(rendered.len() + 32);
                wrapped.push_str("<p class=\"math-display\">");
                wrapped.push_str(&rendered);
                wrapped.push_str("</p>");
                if in_heading {
                    opaque.push_owned_into(&mut html, wrapped);
                } else {
                    let marker = opaque.push_owned(wrapped);
                    non_heading_events.push(Event::InlineHtml(marker.into()));
                }
            }
            Event::FootnoteReference(name) => {
                let label = name.to_string();
                let n = {
                    let entry = fn_ref_seen.entry(label.clone()).or_insert(0);
                    *entry += 1;
                    *entry
                };
                let id = assign_fn_id(&label);
                let num = fn_num.get(&label).copied().unwrap_or(n);
                let rendered = footnote::reference_html(&id, n, num);
                if in_heading {
                    html.push_str(&rendered);
                } else {
                    non_heading_events.push(Event::InlineHtml(rendered.into()));
                }
            }
            Event::Start(Tag::FootnoteDefinition(name)) => {
                flush_events(&mut html, &mut non_heading_events);
                let label = name.to_string();
                let id = assign_fn_id(&label);
                let num = fn_num.get(&label).copied().unwrap_or(fn_order.len() + 1);
                footnote::push_definition_open(&mut html, &id, num);
                fn_def_stack.push(label);
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                flush_events(&mut html, &mut non_heading_events);
                if let Some(label) = fn_def_stack.pop() {
                    let id = assign_fn_id(&label);
                    let ref_count = fn_refs.get(&label).copied().unwrap_or(0);
                    footnote::push_backlinks(&mut html, &id, ref_count);
                }
                html.push_str("</aside>");
            }
            _ => {
                if in_heading {
                    // 标题内部只保留文本与行内代码，避免嵌套块级元素。
                    match event {
                        Event::Text(text) => html.push_str(&crate::utils::html::escape_html(&text)),
                        Event::Code(code) => {
                            html.push_str("<code>");
                            html.push_str(&crate::utils::html::escape_html(&code));
                            html.push_str("</code>");
                        }
                        _ => {}
                    }
                } else if !in_codeblock {
                    non_heading_events.push(event);
                }
            }
        }
    }

    flush_events(&mut html, &mut non_heading_events);

    let html = post_process::wrap_images_with_blur(&html);
    let html = post_process::wrap_tables(&html);
    RenderedContent {
        html: opaque.substitute(clean_html(&html)),
        toc_html,
    }
}
