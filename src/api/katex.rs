//! KaTeX 服务端数学公式渲染。
//!
//! 用纯 Rust 的 [`katex`](https://crates.io/crates/katex-rs) crate 把 TeX 公式
//! 渲染成 HTML span，供 pulldown-cmark 的 `InlineMath` / `DisplayMath` 事件调用。
//!
//! 渲染策略：
//! - `OutputFormat::Html`：只产出视觉层 `<span class="katex">…</span>`，不含 MathML
//!   语义层（`<math>` 等）。这样 sanitizer 无需为 MathML 标签开白名单，XSS 面最小。
//!   屏幕阅读器等无障碍场景的语义损失可接受（本站数学公式占比低）。
//! - `throw_on_error = false`：坏公式渲染成红色错误 span 而非中断整篇文章。
//!
//! 配套资源：前端必须加载 `public/katex/katex.min.css` + `fonts/`（见 Makefile
//! `katex-css`），否则只有裸 span、无数学字体排版。crate 本身不打包 CSS。

use std::borrow::Cow;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use katex::macros::MacroDefinition;
use katex::{KatexContext, OutputFormat, Settings};
use moka::sync::Cache;

/// 物理学常用宏表（对齐 LaTeX `physics` 宏包）。
///
/// - `\divg`（散度）刻意不覆写内置 `\div`（除号 ÷）；
/// - 覆写内置 `\braket` 为物理 2 参数版本（`\langle #1 | #2 \rangle`）；
/// - `\qty(...)` / `\qty[...]` 由 [`expand_qty`] 预转译，这里注册花括号形式 `\qty{...}`。
fn physics_macros() -> &'static [(&'static str, MacroDefinition)] {
    &[
        // 数集
        (r"\RR", MacroDefinition::StaticStr(r"\mathbb{R}")),
        (r"\ZZ", MacroDefinition::StaticStr(r"\mathbb{Z}")),
        (r"\NN", MacroDefinition::StaticStr(r"\mathbb{N}")),
        (r"\QQ", MacroDefinition::StaticStr(r"\mathbb{Q}")),
        (r"\CC", MacroDefinition::StaticStr(r"\mathbb{C}")),
        // 微积分：微分与偏导。`\dd` 不带参数：physics 的花括号参数是可选的，
        // `\frac{\dd}{\dd{t}}` 里的裸 `\dd` 若声明 `#1` 会吞掉 `}` 让整个公式报错；
        // `\dd{x}` 照样展开成 `\mathrm{d}{x}`。
        (r"\dd", MacroDefinition::StaticStr(r"\mathrm{d}")),
        (
            r"\dv",
            MacroDefinition::StaticStr(r"\frac{\mathrm{d}#1}{\mathrm{d}#2}"),
        ),
        (
            r"\pdv",
            MacroDefinition::StaticStr(r"\frac{\partial #1}{\partial #2}"),
        ),
        // 场算子：grad/divg/curl（divg 刻意不复用 \div）
        (r"\grad", MacroDefinition::StaticStr(r"\nabla")),
        (r"\divg", MacroDefinition::StaticStr(r"\nabla \cdot")),
        (r"\curl", MacroDefinition::StaticStr(r"\nabla \times")),
        // 量子力学 Dirac 记号
        (r"\bra", MacroDefinition::StaticStr(r"\langle #1 |")),
        (r"\ket", MacroDefinition::StaticStr(r"| #1 \rangle")),
        (
            r"\braket",
            MacroDefinition::StaticStr(r"\langle #1 | #2 \rangle"),
        ),
        (
            r"\expval",
            MacroDefinition::StaticStr(r"\langle #1 \rangle"),
        ),
        // 向量 / 范数 / 绝对值（自动缩放定界符）
        (r"\abs", MacroDefinition::StaticStr(r"\left| #1 \right|")),
        (r"\norm", MacroDefinition::StaticStr(r"\left\| #1 \right\|")),
        // 单位向量：带帽子
        (r"\vu", MacroDefinition::StaticStr(r"\hat{\vec{#1}}")),
        // 自动缩放圆括号（花括号形式；`\qty(...)` 由 `expand_qty` 预转译）
        (r"\qty", MacroDefinition::StaticStr(r"\left( #1 \right)")),
    ]
}

/// mhchem 键（`\bond{~}` 等）引用的宏，定义取自 KaTeX `contrib/mhchem`。
fn mhchem_macros() -> &'static [(&'static str, MacroDefinition)] {
    &[(
        r"\tripledash",
        MacroDefinition::StaticStr(
            r"{\vphantom{-}\raisebox{2.56mu}{$\mkern2mu\tiny\text{-}\mkern1mu\text{-}\mkern1mu\text{-}\mkern2mu$}}",
        ),
    )]
}

/// 把物理宏表与 mhchem 辅助宏注入到给定 `Settings` 的宏表（覆盖同名内置宏）。
fn inject_macros(settings: &mut Settings) {
    let mut map = settings.macros.borrow_mut();
    for (name, def) in physics_macros().iter().chain(mhchem_macros()) {
        map.insert((*name).to_string(), def.clone());
    }
}

/// 渲染配置工厂（含物理宏与 mhchem 辅助宏）。
fn make_settings(display_mode: bool) -> Settings {
    let mut s = Settings {
        output: OutputFormat::Html,
        display_mode,
        throw_on_error: false,
        ..Settings::default()
    };
    inject_macros(&mut s);
    s
}

thread_local! {
    /// 每线程复用只读的 KaTeX 上下文（`Settings` 含可变宏表，须按次隔离，防止 `\gdef` 跨请求污染）。
    static KATEX_CTX: KatexContext = KatexContext::default();
}

/// 已渲染公式的有界缓存（按 `(display, tex)` 缓存 HTML）。
///
/// 常见数学符号与重复公式（如 `$x$`、`$T$` 及编辑预览/往返校验）可直接复用。
static KATEX_CACHE: LazyLock<Cache<(bool, String), Arc<str>>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(4 * 1024 * 1024)
        .time_to_idle(Duration::from_secs(15 * 60))
        .weigher(|(_, tex): &(bool, String), v: &Arc<str>| {
            u32::try_from(tex.len().saturating_add(v.len())).unwrap_or(u32::MAX)
        })
        .build()
});

/// 把公式中的 `\ce{...}` / `\pu{...}` 预转译为标准 LaTeX（mhchem）。
///
/// `katex-rs` 无 mhchem 解析器，化学公式渲染为红字。这里在渲染前扫描 `\ce`/`\pu`
/// 调用，用嵌套花括号配对读取参数（支持 `\ce{[Cu(NH3)4]^2+}` 这类含 `{}` 的内容），
/// 转译后替换原 `\ce{...}`，其余文本原样拼接。未闭合 `\ce{` 保留原样（让 katex
/// 报红，符合容错设计）。无 `\ce`/`\pu` 时零成本原样返回。
fn expand_chem(tex: &str) -> Cow<'_, str> {
    // 快速路径：绝大多数公式不含化学公式，避免分配。
    if !tex.contains(r"\ce") && !tex.contains(r"\pu") {
        return Cow::Borrowed(tex);
    }
    let mut out = String::with_capacity(tex.len());
    let mut rest = tex;
    loop {
        // 找下一个 `\ce` 或 `\pu`，取较早出现者（两者均为 3 字节 ASCII）。
        let ce = rest.find(r"\ce");
        let pu = rest.find(r"\pu");
        let next = match (ce, pu) {
            (None, None) => None,
            (Some(a), None) => Some((a, false)),
            (None, Some(b)) => Some((b, true)),
            (Some(a), Some(b)) => Some(if a <= b { (a, false) } else { (b, true) }),
        };
        match next {
            None => {
                // 命令之后再无 `\ce`/`\pu`：原样拷贝剩余文本。
                out.push_str(rest);
                return Cow::Owned(out);
            }
            Some((pos, is_pu)) => {
                // 按 &str 切片拷贝原文，保持多字节 UTF-8 完整。
                out.push_str(&rest[..pos]);
                let bytes = rest.as_bytes();
                // 统计命令前连续反斜杠数量：奇数个说明当前 `\` 本身被转义（如 `\\ce{...}`），原样保留。
                let preceding_backslashes = bytes[..pos]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b'\\')
                    .count();
                // `\ce` 与 `\pu` 均为 3 字节，后须紧跟 `{`（避免误匹配 \cellbox 等）。
                let after_cmd = pos + 3;
                if preceding_backslashes % 2 == 0
                    && after_cmd < bytes.len()
                    && bytes[after_cmd] == b'{'
                {
                    // read_braced 按字节索引扫描，仅计数非转义 ASCII `{`/`}`；
                    // 花括号配对不会跨多字节字符边界，返回的切片落在字符边界上，UTF-8 安全。
                    if let Some((content, close_end)) = read_braced(rest, after_cmd) {
                        let translated = if is_pu {
                            crate::api::mhchem::pu(content)
                        } else {
                            crate::api::mhchem::ce(content)
                        };
                        out.push_str(&translated);
                        rest = &rest[close_end..];
                        continue;
                    }
                    // 未闭合 `{`：原样输出含命令在内的剩余文本，交由 katex 报红。
                    out.push_str(&rest[pos..]);
                    return Cow::Owned(out);
                } else {
                    // 转义反斜杠或命令后非 `{`：保留命令字面量，从其后再扫。
                    out.push_str(&rest[pos..after_cmd]);
                    rest = &rest[after_cmd..];
                    continue;
                }
            }
        }
    }
}

/// 把 physics 宏包的定界符形式 `\qty(...)` / `\qty[...]` 预转译为
/// `\left(...\right)` / `\left[...\right]`。
///
/// 宏表里的 `\qty` 只能吃花括号参数：`\qty(\dfrac{a}{b})` 会把 `(` 当成 `#1`，
/// 渲染成「(()a/b)」且不报红字。这里按 TeX 记号扫描：控制序列整体跳过（`\\qty`
/// 不算、`\(` 不计数），只在同一花括号层级内配对同种括号，嵌套的 `\qty(` 各自替换。
/// 括号不闭合的保留原文（与 katex 报错容错一致）。`\qty{...}` 仍走宏表。
fn expand_qty(tex: &str) -> Cow<'_, str> {
    if !tex.contains(r"\qty") {
        return Cow::Borrowed(tex);
    }
    let bytes = tex.as_bytes();
    // (起, 止, 替换文本)：开头替换 `\qty(`（含中间空白），结尾替换配对的 `)`。
    let mut edits: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        let name_start = i + 1;
        let name_end = control_sequence_end(bytes, name_start);
        if &bytes[name_start..name_end] == b"qty" {
            let mut open = name_end;
            while open < bytes.len() && bytes[open].is_ascii_whitespace() {
                open += 1;
            }
            let pair = match bytes.get(open) {
                Some(b'(') => Some((b'(', b')', r"\left(", r"\right)")),
                Some(b'[') => Some((b'[', b']', r"\left[", r"\right]")),
                _ => None,
            };
            if let Some((open_ch, close_ch, left, right)) = pair {
                if let Some(close) = find_matching_delimiter(bytes, open, open_ch, close_ch) {
                    edits.push((i, open + 1, left));
                    edits.push((close, close + 1, right));
                }
            }
        }
        // 从控制序列之后继续扫描，括号内容里的嵌套 `\qty(` 也会被找到。
        i = name_end;
    }
    if edits.is_empty() {
        return Cow::Borrowed(tex);
    }
    edits.sort_unstable_by_key(|&(start, _, _)| start);
    let mut out = String::with_capacity(tex.len() + edits.len() * 4);
    let mut copied = 0;
    for (start, end, replacement) in edits {
        // 替换边界都落在 ASCII 字节上，切片不会截断多字节 UTF-8。
        out.push_str(&tex[copied..start]);
        out.push_str(replacement);
        copied = end;
    }
    out.push_str(&tex[copied..]);
    Cow::Owned(out)
}

/// 控制序列名的结束位置：`start` 指向 `\` 之后。字母串是控制词，否则是单字符控制符。
fn control_sequence_end(bytes: &[u8], start: usize) -> usize {
    match bytes.get(start) {
        Some(b) if b.is_ascii_alphabetic() => {
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            end
        }
        // 非 ASCII 控制符只跳过首字节；续字节 ≥ 0x80，不会被当成定界符。
        Some(_) => start + 1,
        None => start,
    }
}

/// 从 `open`（指向开括号）找同一花括号层级内配对的闭括号位置；先遇到外层 `}` 或到结尾返回 `None`。
fn find_matching_delimiter(bytes: &[u8], open: usize, open_ch: u8, close_ch: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut braces = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i = control_sequence_end(bytes, i + 1);
                continue;
            }
            b'{' => braces += 1,
            b'}' => braces = braces.checked_sub(1)?,
            c if braces == 0 && c == open_ch => depth += 1,
            c if braces == 0 && c == close_ch => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 从 `open`（指向 `{`）读取配对花括号内容，返回 `(内容, 闭括号后位置)`。
/// 不闭合返回 `None`。嵌套 `{}` 正确计数，且跳过 `\{` / `\}` 转义。
fn read_braced(s: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    debug_assert_eq!(bytes[open], b'{');
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                // 跳过 `\\`、`\{`、`\}` 等单字符转义；非 ASCII 续字节 >= 0x80 不可能是 `{`/`}`。
                i += if i + 1 < bytes.len() { 2 } else { 1 };
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[open + 1..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 直接渲染单条公式（不查缓存），供批量并行渲染和缓存回填调用。
pub(crate) fn render_uncached(tex: &str, display: bool) -> String {
    let qty = expand_qty(tex);
    let expanded = expand_chem(&qty);
    let tex_str: &str = &expanded;
    // 每次渲染使用独立 Settings，杜绝 `\gdef` 跨请求污染线程宏表与无界内存增长。
    let settings = make_settings(display);
    KATEX_CTX.with(|ctx| {
        katex::render_to_string(ctx, tex_str, &settings)
            .map(sort_svg_attributes)
            .unwrap_or_else(|_| crate::utils::html::escape_html(tex_str))
    })
}

/// 带缓存渲染公式，返回共享 `Arc<str>`。
pub(crate) fn render_cached(tex: &str, display: bool) -> Arc<str> {
    KATEX_CACHE.get_with((display, tex.to_owned()), || {
        Arc::from(render_uncached(tex, display))
    })
}

/// 渲染内联公式 `$...$`（定界符由 pulldown-cmark 剥除）→ HTML 字符串。
///
/// 渲染失败（坏 TeX）时回退到 HTML 转义后的原文，保证文章不因一个坏公式全篇崩。
pub fn render_inline(tex: &str) -> String {
    render_cached(tex, false).to_string()
}

/// 渲染块级公式 `$$...$$`（定界符由 pulldown-cmark 剥除）→ HTML 字符串。
///
/// 与 [`render_inline`] 同样在失败时回退到转义原文。调用方负责块级包裹
/// （如 `<p class="math-display">`），这里只产出 KaTeX 的 span 串。
pub fn render_display(tex: &str) -> String {
    render_cached(tex, true).to_string()
}

/// 把 `<svg>` / `<path>` 开标签的属性按名称排序。
///
/// `katex-rs` 用 `HashMap` 存 SVG 属性导致输出顺序不确定，会破坏富文本往返守卫
/// （`posts::roundtrip`）的逐字渲染一致性判定。KaTeX 产出的属性值不含 `>` 与 `"`，可直接扫描。
fn sort_svg_attributes(html: String) -> String {
    // 绝大多数公式不含 <svg>/<path>，零拷贝原样返回。
    if !html.contains("<svg ") && !html.contains("<path ") {
        return html;
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some(start) = ["<svg ", "<path "]
        .iter()
        .filter_map(|tag| rest.find(tag))
        .min()
    {
        let Some(end) = rest[start..].find('>').map(|i| start + i) else {
            break;
        };
        let tag_end = rest[start + 1..].find(' ').map_or(end, |i| start + 1 + i);
        let (self_closing, attrs_end) = if rest[..end].ends_with('/') {
            (true, end - 1)
        } else {
            (false, end)
        };
        let mut attrs: Vec<&str> = Vec::new();
        let mut cursor = tag_end;
        let attr_src = &rest[..attrs_end];
        while let Some(eq) = attr_src[cursor..].find("=\"").map(|i| cursor + i) {
            let value_start = eq + 2;
            let Some(value_end) = attr_src[value_start..].find('"').map(|i| value_start + i) else {
                break;
            };
            attrs.push(attr_src[cursor..=value_end].trim_start());
            cursor = value_end + 1;
        }
        attrs.sort_unstable();
        out.push_str(&rest[..tag_end]);
        for attr in attrs {
            out.push(' ');
            out.push_str(attr);
        }
        if self_closing {
            out.push('/');
        }
        out.push('>');
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_renders_ok(tex: &str, display: bool, must_contain: &[&str]) {
        let html = if display {
            render_display(tex)
        } else {
            render_inline(tex)
        };
        assert!(
            !html.contains("katex-error") && !html.contains("#cc0000"),
            "{tex} 不应渲染为错误或红字, got: {html}"
        );
        for needle in must_contain {
            assert!(html.contains(needle), "{tex} 缺少 {needle}, got: {html}");
        }
    }

    #[test]
    fn basic_render_output_format() {
        assert_renders_ok("E = mc^2", false, &["katex"]);
        assert_renders_ok(r"\frac{a}{b}", true, &["katex-display"]);
        // OutputFormat::Html 不应产出 <math> 标签。
        let html = render_inline("a^2 + b^2 = c^2");
        assert!(!html.contains("<math"), "Html 输出不应含 <math>: {html}");
    }

    #[test]
    fn physics_macros_render_without_error() {
        for tex in [
            r"\vu{i}",
            r"\RR",
            r"\ZZ",
            r"\NN",
            r"\QQ",
            r"\CC",
            r"\dv{f}{x}",
            r"\pdv{f}{x}",
            r"\dd{x}",
            r"\bra{\psi}",
            r"\ket{\phi}",
            r"\braket{\psi}{\phi}",
            r"\expval{A}",
            r"\abs{x}",
            r"\norm{v}",
            r"\qty{a + b}",
        ] {
            assert_renders_ok(tex, false, &["katex"]);
        }

        // 裸 `\dd` 不应吞掉后续 `}` 导致报错；带参数时产出直立 d 后紧跟参数。
        for tex in [
            r"\frac{\dd}{\dd{t}}",
            r"\begin{aligned} \oint_{\partial S} \vec{E} \cdot \dd{\vec{l}} &= -\frac{\dd}{\dd{t}} \int_S \vec{B} \cdot \dd{\vec{A}} \end{aligned}",
            r"\frac{\dd}{\dd{t}} \pdv{\mathcal{L}}{\dot{q}_i} - \pdv{\mathcal{L}}{q_i} = 0",
            r"\int f(x) \dd x",
        ] {
            assert_renders_ok(tex, true, &[]);
        }
        assert_renders_ok(r"\dd{x}", false, &[">d<", ">x<"]);

        // `\divg`（散度）与 `\div`（除号 ÷）并存且输出不同。
        let divg = render_inline(r"\divg \vec{F}");
        let div = render_inline(r"a \div b");
        assert!(!divg.contains("katex-error") && !div.contains("katex-error"));
        assert_ne!(divg, div, "\\divg 与 \\div 输出应不同");

        // 定界符形式 `\qty(...)` / `\qty[...]` 等价于 `\left...\right`。
        assert_eq!(
            render_inline(r"\qty(\dfrac{a}{b})"),
            render_inline(r"\left(\dfrac{a}{b}\right)")
        );
        assert_eq!(
            render_display(r"\qty[\frac{1}{2}]"),
            render_display(r"\left[\frac{1}{2}\right]")
        );
    }

    #[test]
    fn expand_qty_cases() {
        for (input, expected) in [
            (r"\qty(\dfrac{a}{b})", r"\left(\dfrac{a}{b}\right)"),
            (r"\qty[a, b]", r"\left[a, b\right]"),
            (r"\qty (x)", r"\left(x\right)"),
            (r"\qty(f(x) + g(x))^2", r"\left(f(x) + g(x)\right)^2"),
            (r"\qty(f\qty(x))", r"\left(f\left(x\right)\right)"),
            (r"\qty(\text{)} x)", r"\left(\text{)} x\right)"),
            (r"\qty(\{x\} \))", r"\left(\{x\} \)\right)"),
            (r"\qty(\text{浓度})", r"\left(\text{浓度}\right)"),
            (r"a \qty(b) c \qty[d]", r"a \left(b\right) c \left[d\right]"),
        ] {
            assert_eq!(expand_qty(input), expected, "input: {input}");
        }
        for untouched in [
            r"\qty{a + b}",
            r"\qtyx(a)",
            r"a \\qty(b)",
            r"\qty(a",
            r"{\qty(a} )",
            r"x^2",
        ] {
            assert!(
                matches!(expand_qty(untouched), Cow::Borrowed(s) if s == untouched),
                "{untouched} 应原样保留"
            );
        }
    }

    #[test]
    fn mhchem_renders_and_expands() {
        for (tex, display) in [
            (r"\ce{H2O}", false),
            (r"\pu{9.8 m/s^2}", false),
            (r"\ce{[Cu(NH3)4]^2+}", false),
            (r"\ce{2H2 + O2 -> 2H2O}", true),
            (r"\ce{CaCO3 ->[\Delta] CaO + CO2 ^}", true),
            (r"\ce{CO2 + H2O <=> H2CO3}", true),
            (r"\ce{A <--> B}", true),
            (r"\ce{A <=>> B}", true),
            (r"\ce{A <<=> B}", true),
            (r"\ce{A <-> B}", true),
            (r"\ce{A <- B}", true),
            (r"\ce{A ->[H2O][\Delta] B}", true),
            (r"\ce{A <=>[k_1][k_2] B}", true),
            (r"\ce{A\bond{~}B}", true),
            (r"\ce{A\bond{~-}B}", true),
            (r"\ce{A\bond{~=}B}", true),
            (r"\ce{A\bond{-~-}B}", true),
            (r"\ce{^{227}_{90}Th}", true),
        ] {
            assert_renders_ok(tex, display, &["katex"]);
        }

        // `\pu` 必须真正转译，不得原样残留；多字节 UTF-8 原样保留。
        let pu = expand_chem(r"\pu{9.8 m/s^2}");
        assert_ne!(pu, r"\pu{9.8 m/s^2}");
        assert!(!pu.contains(r"\pu{"), "不应残留 \\pu{{: {pu}");

        let utf8 = expand_chem(r"\text{浓度} \ce{H2O}");
        assert!(
            utf8.contains("浓度") && !utf8.contains(r"\ce{"),
            "got: {utf8}"
        );
        assert_eq!(expand_chem("纯中文无公式"), "纯中文无公式");
    }

    #[test]
    fn middle_dot_rendering_cases() {
        for (tex, display, must_contain) in [
            (r"\text{m·K}", false, &["⋅"][..]),
            (r"b \approx 2.898\times10^{-3}\,\text{m·K}", false, &[]),
            (r"\textbf{m·K}", false, &[]),
            (r"\textit{m·K}", false, &[]),
            (r"\texttt{m·K}", false, &[]),
            ("a · b", false, &["mpunct"]),
            (r"T = \frac{b}{\lambda}, \text{单位 m·K}", true, &[]),
        ] {
            assert_renders_ok(tex, display, must_contain);
        }
    }

    #[test]
    fn svg_attribute_sorting_and_determinism() {
        let first = render_display(r"\sqrt{\pi} + \sqrt{\frac{a}{b}}");
        assert!(first.contains("<svg"), "应含 svg, got: {first}");
        for _ in 0..20 {
            assert_eq!(first, render_display(r"\sqrt{\pi} + \sqrt{\frac{a}{b}}"));
        }

        let html = r#"<span class="a"><svg xmlns="x" width="1em" height="2em"><path d="M0 0 L1 1"/></svg></span>"#;
        assert_eq!(
            sort_svg_attributes(html.to_string()),
            r#"<span class="a"><svg height="2em" width="1em" xmlns="x"><path d="M0 0 L1 1"/></svg></span>"#
        );
    }

    #[test]
    fn gdef_does_not_poison_subsequent_renders_on_same_thread() {
        let _ = render_uncached(r"\gdef\RR{\text{PWNED}}", false);
        let after = render_uncached(r"\RR + 0", false);
        assert!(
            !after.contains("PWNED"),
            "全局宏定义不得污染后续渲染: {after}"
        );
    }

    #[test]
    fn expand_chem_preserves_unclosed_escaped_and_escaped_braces() {
        assert_eq!(expand_chem(r"\ce{H2O"), r"\ce{H2O");
        assert_eq!(expand_chem(r"a \\ce{H2O}"), r"a \\ce{H2O}");
        let escaped_brace = expand_chem(r"\ce{A \} B}");
        assert!(
            !escaped_brace.ends_with(" B}"),
            "转义花括号不应提前截断: {escaped_brace}"
        );
    }
}
