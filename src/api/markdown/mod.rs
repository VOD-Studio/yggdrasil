//! Markdown 渲染与目录生成。
//!
//! 使用 pulldown-cmark 解析 Markdown，两遍遍历事件：
//! - 第一遍收集标题、脚注引用、检测原始 HTML，并批量并行预渲染未缓存的 KaTeX 公式与 Mermaid 图表；
//! - 第二遍按两条安全等价路径输出：
//!   - **无原始 HTML 路径**：所有链接/图片/代码块/公式/表格均在渲染时执行与 `sanitizer` 等价的白名单校验与转义，免除全量 `lol_html` 重解析及后处理正则回扫；
//!   - **含原始 HTML 路径**：可信的代码高亮、KaTeX 公式与 Mermaid SVG 先存入随机 nonce 占位表（[`OpaqueBlocks`]），仅对轻量的文本与原始 HTML 外壳运行 `clean_html`，再单遍上下文安全替换回正文。

mod code_block;
mod footnote;
mod heading;
pub(crate) mod mermaid;
pub(crate) mod pool;
mod post_process;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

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

/// 含原始 HTML 文档的可信片段占位表（高亮代码块、KaTeX 公式、Mermaid SVG）。
///
/// 占位符含单次渲染随机 UUID nonce；回填时跟踪 HTML 标签状态，
/// 拒绝替换落入 `<...>` 属性上下文内的占位符，杜绝未闭合原始标签引发的属性逃逸。
struct OpaqueBlocks {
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
    fn new() -> Self {
        Self {
            nonce: uuid::Uuid::new_v4().simple().to_string(),
            blocks: Vec::new(),
        }
    }

    fn push_owned(&mut self, html: String) -> String {
        let idx = self.blocks.len();
        self.blocks.push(OpaqueItem::Owned(html));
        format!("ygg-opaque-{}-{idx}-end", self.nonce)
    }

    fn push_shared(&mut self, html: Arc<str>) -> String {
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
    fn substitute(self, html: String) -> String {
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

/// 转义 `href` / `src` 属性值（与 `pulldown-cmark` 的 `escape_href` 规则一致）。
#[inline]
fn push_escaped_href(out: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let is_safe = matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'('..=b';'
                | b'='
                | b'?'..=b'Z'
                | b'_'
                | b'a'..=b'z'
                | b'~'
        );
        if is_safe {
            continue;
        }
        out.push_str(&s[last..i]);
        match b {
            b'&' => out.push_str("&amp;"),
            b'\'' => out.push_str("&#x27;"),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

/// 转义 HTML 文本节点特殊字符（`& < > "`，与 pulldown-cmark 一致）。
#[inline]
fn push_escaped_text(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => continue,
        };
        out.push_str(&s[last..i]);
        out.push_str(esc);
        last = i + 1;
    }
    out.push_str(&s[last..]);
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

/// 构建带安全 URL 校验与 `rel="noopener noreferrer"` 的 `<a>` 开标签。
fn format_safe_link_open(link_type: LinkType, dest_url: &str, title: &str) -> String {
    let mut out = String::with_capacity(dest_url.len() + title.len() + 48);
    out.push_str("<a");
    if link_type == LinkType::Email {
        let mut full = String::with_capacity(7 + dest_url.len());
        full.push_str("mailto:");
        full.push_str(dest_url);
        if crate::api::sanitizer::is_safe_article_url(&full) {
            out.push_str(" href=\"");
            push_escaped_href(&mut out, &full);
            out.push('"');
        }
    } else if crate::api::sanitizer::is_safe_article_url(dest_url) {
        out.push_str(" href=\"");
        push_escaped_href(&mut out, dest_url);
        out.push('"');
    }
    if !title.is_empty() {
        out.push_str(" title=\"");
        push_escaped_text(&mut out, title);
        out.push('"');
    }
    out.push_str(" rel=\"noopener noreferrer\">");
    out
}

/// 构建带安全 URL 校验与 `/uploads/` blur-up 包裹的 `<img>` 片段。
fn format_safe_image(dest_url: &str, title: &str, alt: &str) -> String {
    let safe_url = crate::api::sanitizer::is_safe_article_url(dest_url);
    let mut alt_escaped = String::with_capacity(alt.len());
    push_escaped_text(&mut alt_escaped, alt);

    if safe_url && dest_url.starts_with("/uploads/") && title.is_empty() {
        let mut src_escaped = String::with_capacity(dest_url.len());
        push_escaped_href(&mut src_escaped, dest_url);
        let mut out = String::with_capacity(src_escaped.len() * 2 + alt_escaped.len() * 2 + 128);
        post_process::push_blur_img(&mut out, dest_url, &src_escaped, &alt_escaped);
        return out;
    }

    let mut out = String::with_capacity(dest_url.len() + alt_escaped.len() + title.len() + 32);
    out.push_str("<img");
    if safe_url {
        out.push_str(" src=\"");
        push_escaped_href(&mut out, dest_url);
        out.push('"');
    }
    out.push_str(" alt=\"");
    out.push_str(&alt_escaped);
    out.push('"');
    if !title.is_empty() {
        out.push_str(" title=\"");
        push_escaped_text(&mut out, title);
        out.push('"');
    }
    out.push_str(" />");
    out
}

fn render_events(events: Vec<Event<'_>>, input_len: usize) -> RenderedContent {
    // 1. 第一遍：收集标题、脚注引用、检测原始 HTML，并登记待并行渲染的公式与 Mermaid 图表。
    let mut headings: Vec<(u8, String, String)> = Vec::new();
    let mut current_heading: Option<(u8, String)> = None;
    let mut fn_refs: HashMap<String, usize> = HashMap::new();
    let mut fn_order: Vec<String> = Vec::new();
    let mut heading_ids = heading::HeadingIds::default();

    let mut has_raw_html = false;
    // 按出现顺序记录每处公式的渲染槽位：命中缓存直接持有 Arc<str>，未命中记为 None 待批量回填，
    // 第二遍 O(1) 顺次消费，避免重复查 moka 缓存。
    let mut math_slots: Vec<Option<Arc<str>>> = Vec::new();
    let mut math_miss_indices: Vec<(usize, bool, String)> = Vec::new();
    let mut uncached_math_seen: HashSet<(bool, String)> = HashSet::new();
    let mut uncached_math_jobs: Vec<(bool, String)> = Vec::new();
    let mut mermaid_jobs: Vec<(String, usize)> = Vec::new();
    let mut in_mermaid_scan = false;
    let mut mermaid_scan_buf = String::new();

    for event in &events {
        match event {
            Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::HtmlBlock) => {
                has_raw_html = true;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                current_heading = Some((heading::heading_level(*level), String::new()));
            }
            Event::Text(text) => {
                if let Some((_, ref mut content)) = current_heading {
                    content.push_str(text);
                }
                if in_mermaid_scan {
                    mermaid_scan_buf.push_str(text);
                }
            }
            Event::Code(code) => {
                if let Some((_, ref mut content)) = current_heading {
                    content.push_str(code);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((lvl, text)) = current_heading.take() {
                    let id = heading_ids.assign(&text);
                    headings.push((lvl, text, id));
                }
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang)))
                if code_block::is_mermaid_fence(Some(lang.as_ref())) =>
            {
                in_mermaid_scan = true;
                mermaid_scan_buf.clear();
            }
            Event::End(TagEnd::CodeBlock) if in_mermaid_scan => {
                let ordinal = mermaid_jobs.len();
                mermaid_jobs.push((std::mem::take(&mut mermaid_scan_buf), ordinal));
                in_mermaid_scan = false;
            }
            Event::InlineMath(tex) => {
                if let Some(hit) = crate::api::katex::lookup_cached(tex, false) {
                    math_slots.push(Some(hit));
                } else {
                    let slot = math_slots.len();
                    math_slots.push(None);
                    let owned = tex.to_string();
                    if uncached_math_seen.insert((false, owned.clone())) {
                        uncached_math_jobs.push((false, owned.clone()));
                    }
                    math_miss_indices.push((slot, false, owned));
                }
            }
            Event::DisplayMath(tex) => {
                if let Some(hit) = crate::api::katex::lookup_cached(tex, true) {
                    math_slots.push(Some(hit));
                } else {
                    let slot = math_slots.len();
                    math_slots.push(None);
                    let owned = tex.to_string();
                    if uncached_math_seen.insert((true, owned.clone())) {
                        uncached_math_jobs.push((true, owned.clone()));
                    }
                    math_miss_indices.push((slot, true, owned));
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

    // 批量并行渲染未命中的 KaTeX 公式，写入公式缓存并回填槽位。
    if !uncached_math_jobs.is_empty() {
        let rendered: HashMap<(bool, String), Arc<str>> =
            pool::par_map(uncached_math_jobs, |(display, tex)| {
                let html: Arc<str> = Arc::from(crate::api::katex::render_uncached(&tex, display));
                crate::api::katex::store_cached(&tex, display, Arc::clone(&html));
                ((display, tex), html)
            })
            .into_iter()
            .collect();
        for (slot, display, tex) in math_miss_indices {
            if let Some(html) = rendered.get(&(display, tex)) {
                math_slots[slot] = Some(Arc::clone(html));
            }
        }
    }

    // 批量并行渲染全部 Mermaid 图表（已缓存项直接命中，未命中项浅/深双主题并行）。
    let mermaid_rendered = mermaid::render_batch(mermaid_jobs);
    let math_bytes: usize = math_slots
        .iter()
        .filter_map(|s| s.as_deref())
        .map(str::len)
        .sum();
    let mermaid_bytes: usize = if has_raw_html {
        0
    } else {
        mermaid_rendered
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|s| s.len())
            .sum()
    };
    let mut math_iter = math_slots.into_iter();
    let mut mermaid_results = mermaid_rendered.into_iter();

    // 按 label 首次出现顺序分配显示编号（1-based）。脚注定义内查此表取 display_num。
    let fn_num: HashMap<&String, usize> = fn_order
        .iter()
        .enumerate()
        .map(|(i, label)| (label, i + 1))
        .collect();

    // 2. 生成目录 HTML
    let toc_html = heading::generate_toc_html(&headings);

    // 3. 第二遍：生成 HTML（按已知公式与图表体积一次预分配，避免大文档多次 realloc）
    let mut html = String::with_capacity(
        input_len * 2 + if has_raw_html { 0 } else { math_bytes } + mermaid_bytes + 256,
    );
    let mut opaque = if has_raw_html {
        Some(OpaqueBlocks::new())
    } else {
        None
    };
    let mut heading_idx = 0;
    let mut in_heading = false;
    let mut in_table = false;
    let mut in_codeblock = false;
    let mut code_lang: Option<String> = None;
    let mut code_runnable: Option<(String, String)> = None;
    let mut code_buffer = String::new();
    let mut non_heading_events: Vec<Event> = Vec::new();
    let mut fn_ref_seen: HashMap<String, usize> = HashMap::new();
    let mut fn_def_stack: Vec<String> = Vec::new();

    // 无原始 HTML 路径下拦截图片以收集 alt 文本并直出安全/blur-up 标签。
    let mut image_depth: usize = 0;
    let mut image_url = String::new();
    let mut image_title = String::new();
    let mut image_alt = String::new();

    for event in events {
        // 无原始 HTML 路径下收集图片内联子事件为 alt 纯文本（与 pulldown-cmark 行为一致）。
        if !has_raw_html && image_depth > 0 {
            match event {
                Event::Start(Tag::Image { .. }) => {
                    image_depth += 1;
                }
                Event::End(TagEnd::Image) => {
                    image_depth -= 1;
                    if image_depth == 0 {
                        let rendered = format_safe_image(&image_url, &image_title, &image_alt);
                        non_heading_events.push(Event::InlineHtml(rendered.into()));
                        image_url.clear();
                        image_title.clear();
                        image_alt.clear();
                    }
                }
                Event::Text(text) | Event::Code(text) => image_alt.push_str(&text),
                Event::InlineMath(tex) | Event::DisplayMath(tex) => {
                    let _ = math_iter.next();
                    image_alt.push_str(&tex);
                }
                Event::SoftBreak | Event::HardBreak => image_alt.push(' '),
                _ => {}
            }
            continue;
        }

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
                        "<a class=\"anchor\" aria-hidden=\"true\" href=\"#{id}\" rel=\"noopener noreferrer\">#</a></{tag}>"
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
                    let rendered = mermaid_results
                        .next()
                        .unwrap_or_else(|| Err("图表渲染序列不匹配".to_string()));
                    match rendered {
                        Ok(inner) => {
                            html.push_str(r#"<figure class="mermaid-diagram">"#);
                            if let Some(op) = opaque.as_mut() {
                                op.push_shared_into(&mut html, inner);
                            } else {
                                html.push_str(&inner);
                            }
                            html.push_str("</figure>");
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "Mermaid 图表渲染失败");
                            html.push_str(r#"<pre class="mermaid-error"><code>"#);
                            html.push_str(&crate::utils::html::escape_html(&code_buffer));
                            html.push_str("</code></pre>");
                        }
                    }
                } else if let Some(op) = opaque.as_mut() {
                    let mut block = String::with_capacity(code_buffer.len() * 2 + 64);
                    code_block::push_highlighted_code_block(
                        &mut block,
                        info,
                        code_runnable.take(),
                        &code_buffer,
                    );
                    op.push_owned_into(&mut html, block);
                } else {
                    code_block::push_highlighted_code_block(
                        &mut html,
                        info,
                        code_runnable.take(),
                        &code_buffer,
                    );
                }
                in_codeblock = false;
            }
            Event::InlineMath(tex) => {
                let rendered = math_iter
                    .next()
                    .flatten()
                    .unwrap_or_else(|| crate::api::katex::render_cached(&tex, false));
                if let Some(op) = opaque.as_mut() {
                    if in_heading {
                        op.push_shared_into(&mut html, rendered);
                    } else {
                        let marker = op.push_shared(rendered);
                        non_heading_events.push(Event::InlineHtml(marker.into()));
                    }
                } else if in_heading {
                    html.push_str(&rendered);
                } else if !in_table {
                    // 表格外部可安全先刷缓冲再直写，省去二次 String 拷贝。
                    flush_events(&mut html, &mut non_heading_events);
                    html.push_str(&rendered);
                } else {
                    non_heading_events.push(Event::InlineHtml(rendered.to_string().into()));
                }
            }
            Event::DisplayMath(tex) => {
                let rendered = math_iter
                    .next()
                    .flatten()
                    .unwrap_or_else(|| crate::api::katex::render_cached(&tex, true));
                if let Some(op) = opaque.as_mut() {
                    let mut wrapped = String::with_capacity(rendered.len() + 32);
                    wrapped.push_str("<p class=\"math-display\">");
                    wrapped.push_str(&rendered);
                    wrapped.push_str("</p>");
                    if in_heading {
                        op.push_owned_into(&mut html, wrapped);
                    } else {
                        let marker = op.push_owned(wrapped);
                        non_heading_events.push(Event::InlineHtml(marker.into()));
                    }
                } else if in_heading {
                    html.push_str("<p class=\"math-display\">");
                    html.push_str(&rendered);
                    html.push_str("</p>");
                } else if !in_table {
                    flush_events(&mut html, &mut non_heading_events);
                    html.push_str("<p class=\"math-display\">");
                    html.push_str(&rendered);
                    html.push_str("</p>");
                } else {
                    let mut wrapped = String::with_capacity(rendered.len() + 32);
                    wrapped.push_str("<p class=\"math-display\">");
                    wrapped.push_str(&rendered);
                    wrapped.push_str("</p>");
                    non_heading_events.push(Event::InlineHtml(wrapped.into()));
                }
            }
            Event::FootnoteReference(name) => {
                let label = name.to_string();
                let n = {
                    let entry = fn_ref_seen.entry(label.clone()).or_insert(0);
                    *entry += 1;
                    *entry
                };
                let id = footnote::footnote_id(&label);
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
                let id = footnote::footnote_id(&label);
                let num = fn_num.get(&label).copied().unwrap_or(fn_order.len() + 1);
                footnote::push_definition_open(&mut html, &id, num);
                fn_def_stack.push(label);
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                flush_events(&mut html, &mut non_heading_events);
                if let Some(label) = fn_def_stack.pop() {
                    let id = footnote::footnote_id(&label);
                    let ref_count = fn_refs.get(&label).copied().unwrap_or(0);
                    footnote::push_backlinks(&mut html, &id, ref_count);
                }
                html.push_str("</aside>");
            }
            Event::Start(Tag::Table(alignments)) if !has_raw_html && !in_heading => {
                in_table = true;
                // pulldown-cmark 的表格对齐会产出 style="text-align:..."，
                // sanitizer 不放行 td/th 的 style，故置为 Alignment::None 保持输出一致。
                non_heading_events.push(Event::Html("<div class=\"table-wrap\">".into()));
                non_heading_events.push(Event::Start(Tag::Table(vec![
                    Alignment::None;
                    alignments.len()
                ])));
            }
            Event::End(TagEnd::Table) if !has_raw_html && !in_heading => {
                in_table = false;
                non_heading_events.push(Event::End(TagEnd::Table));
                non_heading_events.push(Event::Html("</div>".into()));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            }) if !has_raw_html && !in_heading => {
                let open = format_safe_link_open(link_type, &dest_url, &title);
                non_heading_events.push(Event::InlineHtml(open.into()));
            }
            Event::End(TagEnd::Link) if !has_raw_html && !in_heading => {
                non_heading_events.push(Event::InlineHtml("</a>".into()));
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) if !has_raw_html && !in_heading => {
                image_depth = 1;
                image_url.clear();
                image_url.push_str(&dest_url);
                image_title.clear();
                image_title.push_str(&title);
                image_alt.clear();
            }
            _ => {
                if in_heading {
                    // 标题内部只保留文本与行内代码，避免嵌套块级元素。
                    match event {
                        Event::Text(text) => push_escaped_text(&mut html, &text),
                        Event::Code(code) => {
                            html.push_str("<code>");
                            push_escaped_text(&mut html, &code);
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

    if let Some(op) = opaque {
        let html = post_process::wrap_images_with_blur(&html);
        let html = post_process::wrap_tables(&html);
        RenderedContent {
            html: op.substitute(clean_html(&html)),
            toc_html,
        }
    } else {
        RenderedContent { html, toc_html }
    }
}
