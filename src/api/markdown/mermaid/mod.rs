//! Mermaid 服务端渲染（merman，Mermaid 12.1 的 Rust 实现）。
//!
//! 每个 ```` ```mermaid ```` 块渲染成浅色、深色两份内联 SVG：
//! `<div class="mermaid-light">…</div><div class="mermaid-dark">…</div>`，由 CSS 按 `html.dark`
//! 显示其一（`styles/components/mermaid.css`）。HTML 标签模式，字宽见 [`metrics`]。
//! 渲染失败时降级为 `<pre class="mermaid-error">` 显示源码，文章照常保存。
//!
//! SVG 含 `<style>`、`foreignObject` 等 sanitizer 不放行的内容，所以 Markdown 管线先输出
//! 占位符、sanitize 之后再换成 SVG（[`Diagrams`]）；SVG 由 merman 生成，作者文本已被其转义。

mod config;
mod metrics;
mod svg;

use std::borrow::Cow;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use merman::svg::SvgRenderOptions;
use merman::{
    MermaidEngine, OperationControl, RenderOutput, RenderRequest, Renderer,
    SourcePresentationConfig, SvgRequest,
};
use moka::sync::Cache;
use sha2::{Digest, Sha256};

/// 子图框重叠时 `nodeSpacing` 的最大加宽档数（每档 10px，起点 50）。
const MAX_SPACING_STEPS: u32 = 8;

type DiagramCache = Cache<(String, usize), Arc<str>>;

// 同一张图在编辑器预览、正文保存和往返校验中反复出现。按源码、成品字节计入容量。
static DIAGRAM_CACHE: LazyLock<DiagramCache> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(8 * 1024 * 1024)
        .time_to_idle(Duration::from_secs(15 * 60))
        .weigher(|(source, _): &(String, usize), svg: &Arc<str>| {
            u32::try_from(source.len().saturating_add(svg.len())).unwrap_or(u32::MAX)
        })
        .build()
});

/// 渲染一张图的浅色与深色两份 SVG，返回两个 `div`。
///
/// `ordinal` 为该图在文档中的序号，与源码摘要一起构成 SVG id，保证同页多图 id 不冲突、
/// 同一输入结果完全确定（往返守卫依赖这一点）。
pub(crate) fn render_diagram(source: &str, ordinal: usize) -> Result<Arc<str>, String> {
    DIAGRAM_CACHE
        .try_get_with((source.to_owned(), ordinal), || {
            render_uncached(source, ordinal).map(Arc::from)
        })
        .map_err(|error| (*error).clone())
}

fn diagram_ids(source: &str, ordinal: usize) -> (String, String) {
    let hash = hex::encode(&Sha256::digest(source.as_bytes())[..4]);
    let light_id = merman::svg::sanitize_svg_id(&format!("mermaid-{hash}-{ordinal}-l"));
    let dark_id = merman::svg::sanitize_svg_id(&format!("mermaid-{hash}-{ordinal}-d"));
    (light_id, dark_id)
}

fn finalize_pair(
    source: &str,
    light_id: &str,
    dark_id: &str,
    mut light: String,
    dark_initial: Result<String, String>,
) -> Result<String, String> {
    let mut node_spacing = None;
    for step in 1..=MAX_SPACING_STEPS {
        if !svg::has_cluster_overlap(&light) {
            break;
        }
        let spacing = 50 + 10 * step;
        light = render_one(false, Some(spacing), source, light_id)?;
        node_spacing = Some(spacing);
    }
    // 无子图重叠时直接复用并行预渲染的深色版本；有重叠时按最终间距重排，保证几何一致。
    let dark = if let Some(spacing) = node_spacing {
        render_one(true, Some(spacing), source, dark_id)?
    } else {
        dark_initial?
    };
    Ok(format!(
        r#"<div class="mermaid-light">{}</div><div class="mermaid-dark">{}</div>"#,
        svg::finish(&light, &config::fixup_css(light_id, false)),
        svg::finish(&dark, &config::fixup_css(dark_id, true))
    ))
}

fn render_uncached(source: &str, ordinal: usize) -> Result<String, String> {
    let (light_id, dark_id) = diagram_ids(source, ordinal);
    let tasks = vec![
        (false, source.to_owned(), light_id.clone()),
        (true, source.to_owned(), dark_id.clone()),
    ];
    let mut pair = crate::api::markdown::pool::par_map(tasks, |(dark, src, id)| {
        render_one(dark, None, &src, &id)
    });
    let dark = pair.pop().expect("深色任务结果");
    let light = pair.pop().expect("浅色任务结果")?;
    finalize_pair(source, &light_id, &dark_id, light, dark)
}

/// 批量渲染一篇文档内的全部 Mermaid 图表：先查缓存，未命中项在线程池内并行渲染浅/深双主题。
pub(crate) fn render_batch(requests: Vec<(String, usize)>) -> Vec<Result<Arc<str>, String>> {
    if requests.is_empty() {
        return Vec::new();
    }
    let mut results: Vec<Option<Result<Arc<str>, String>>> = vec![None; requests.len()];
    let mut misses: Vec<(usize, String, usize, String, String)> = Vec::new();

    for (idx, (source, ordinal)) in requests.into_iter().enumerate() {
        let key = (source, ordinal);
        if let Some(hit) = DIAGRAM_CACHE.get(&key) {
            results[idx] = Some(Ok(hit));
        } else {
            let (source, ordinal) = key;
            let (light_id, dark_id) = diagram_ids(&source, ordinal);
            misses.push((idx, source, ordinal, light_id, dark_id));
        }
    }

    if !misses.is_empty() {
        let mut tasks: Vec<(bool, String, String)> = Vec::with_capacity(misses.len() * 2);
        for (_, source, _, light_id, dark_id) in &misses {
            tasks.push((false, source.clone(), light_id.clone()));
            tasks.push((true, source.clone(), dark_id.clone()));
        }
        let mut rendered = crate::api::markdown::pool::par_map(tasks, |(dark, src, id)| {
            render_one(dark, None, &src, &id)
        })
        .into_iter();

        for (idx, source, ordinal, light_id, dark_id) in misses {
            let light = rendered.next().expect("浅色渲染结果");
            let dark = rendered.next().expect("深色渲染结果");
            let final_res = light
                .and_then(|l| finalize_pair(&source, &light_id, &dark_id, l, dark))
                .map(|html| {
                    let arc: Arc<str> = Arc::from(html);
                    DIAGRAM_CACHE.insert((source, ordinal), Arc::clone(&arc));
                    arc
                });
            results[idx] = Some(final_res);
        }
    }

    results
        .into_iter()
        .map(|slot| slot.expect("每张图表应有渲染结果"))
        .collect()
}

fn render_one(
    dark: bool,
    node_spacing: Option<u32>,
    source: &str,
    id: &str,
) -> Result<String, String> {
    let config =
        SourcePresentationConfig::from_value(config::site_config(dark, node_spacing, source));
    let request = SvgRequest {
        environment: metrics::environment(),
        options: SvgRenderOptions {
            diagram_id: Some(id.to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    // 第三方解析器面对作者输入若 panic，不能让文章保存失败。
    let result = catch_unwind(AssertUnwindSafe(|| {
        Renderer::new()
            .with_presentation_engine(MermaidEngine::new().with_site_config(config))
            .render(RenderRequest::svg(source, OperationControl::new(), request))
    }));
    match result {
        Ok(Ok(RenderOutput::Svg(Some(svg)))) => Ok(svg.svg().to_string()),
        Ok(Ok(_)) => Err("未识别的 Mermaid 图表类型".to_string()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("图表渲染器内部错误".to_string()),
    }
}

/// 一次 Markdown 渲染中的全部图表：先写占位符，sanitize 之后再换成 SVG。
///
/// 占位符含随机 nonce，只在本次渲染内有效，作者在正文里写同样的文字不会被替换。
#[cfg(test)]
struct Diagrams {
    nonce: String,
    rendered: Vec<Arc<str>>,
}

#[cfg(test)]
impl Diagrams {
    fn new() -> Self {
        Self {
            nonce: uuid::Uuid::new_v4().simple().to_string(),
            rendered: Vec::new(),
        }
    }

    fn marker(&self, index: usize) -> String {
        format!("ygg-mermaid-{}-{index}-end", self.nonce)
    }

    /// 把已 sanitize 的 HTML 中的占位符换成 SVG。
    fn substitute(self, html: String) -> String {
        if self.rendered.is_empty() {
            return html;
        }

        let prefix = format!("ygg-mermaid-{}-", self.nonce);
        let svg_bytes: usize = self.rendered.iter().map(|svg| svg.len()).sum();
        let mut output = String::with_capacity(html.len() + svg_bytes);
        let mut pending: Vec<_> = self.rendered.into_iter().map(Some).collect();
        let mut copied = 0;
        // 只扫描清理后的 HTML，按索引拼接图表。已输出的 SVG 不再参与查找。
        for (start, _) in html.match_indices(&prefix) {
            let after_prefix = start + prefix.len();
            let suffix = &html[after_prefix..];
            let (digits, tail) =
                suffix.split_at(suffix.bytes().take_while(u8::is_ascii_digit).count());
            if !tail.starts_with("-end") || (digits.len() > 1 && digits.starts_with('0')) {
                continue;
            }
            let Some(svg) = digits
                .parse::<usize>()
                .ok()
                .and_then(|index| pending.get_mut(index))
                .and_then(Option::take)
            else {
                continue;
            };
            output.push_str(&html[copied..start]);
            output.push_str(&svg);
            copied = after_prefix + digits.len() + "-end".len();
        }
        output.push_str(&html[copied..]);
        for (index, svg) in pending.iter().enumerate() {
            if svg.is_some() {
                tracing::error!(index, "Mermaid 占位符在清理后丢失");
            }
        }
        output
    }
}

/// 删掉深色版本，只留浅色 SVG（Feed 阅读器没有站点 CSS，不处理会同时显示两份）。
pub(crate) fn strip_dark_variants(html: &str) -> Cow<'_, str> {
    const OPEN: &str = r#"<div class="mermaid-dark">"#;
    // 图表末尾特有的结束序列；只删到 `</svg></div>`，保留 `</figure>`。
    const CLOSE: &str = "</svg></div></figure>";
    const KEEP: usize = "</figure>".len();
    if !html.contains(OPEN) {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let Some(close) = rest[start..].find(CLOSE) else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + close + CLOSE.len() - KEEP..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::markdown::render_markdown_enhanced;
    use merman::svg::TextStyle;

    const OVERLAP_FIXTURE: &str = r#"flowchart TD
    subgraph CargoChef [Cargo Chef 3 阶段缓存物理分层]
        Planner[Stage 1: Planner<br/>生成 recipe.json 依赖清单] --> Cooker
        Cooker[Stage 2: Cooker 阶段<br/>仅根据 recipe.json 编译第三方依赖 .rlib] --> Builder
        Builder[Stage 3: Builder 阶段<br/>注入应用源码 src/ 进行应用链接]
    end

    subgraph CacheMechanism ["BuildKit + GHA Cache (mode=max)"]
        CookerCache[(GHA Cache Server<br/>scope=amd64 / arm64<br/>缓存完整 .rlib 中间产物)]
        Cooker <-->|源码未改动依赖时秒级命中| CookerCache
    end

    style CargoChef fill:#0f172a,stroke:#334155,color:#fff
    style CacheMechanism fill:#1e1b4b,stroke:#6366f1,color:#fff
"#;

    const SIMPLE: &str = "```mermaid\nflowchart LR\n  A[开始] --> B[结束]\n```";

    fn regular(size: f64) -> TextStyle {
        TextStyle {
            font_size: size,
            ..Default::default()
        }
    }

    #[test]
    fn text_width_takes_widest_font_and_falls_back() {
        let a = metrics::text_width_px("A", &regular(16.0));
        // SF Pro Text 的 'A' 最宽：0.673828125 em 向上取整到 0.674。
        assert!((a - 0.674 * 16.0).abs() < 1e-9, "{a}");
        // 西文字体都没有「中」，回退到 Noto Sans CJK 的 1 em。
        assert!((metrics::text_width_px("中", &regular(16.0)) - 16.0).abs() < 1e-9);
        // 基本多文种平面以外按 1 em 计。
        assert!((metrics::text_width_px("😀", &regular(16.0)) - 16.0).abs() < 1e-9);
        // 零宽字符不占宽度。
        assert_eq!(metrics::text_width_px("A\u{200B}", &regular(16.0)), a);
        let bold = TextStyle {
            font_weight: Some("700".into()),
            ..regular(16.0)
        };
        assert!(metrics::text_width_px("A", &bold) > a);
    }

    fn split_variants(inner: &str) -> (&str, &str) {
        let dark_at = inner.find(r#"<div class="mermaid-dark">"#).unwrap();
        (&inner[..dark_at], &inner[dark_at..])
    }

    fn view_box(svg: &str) -> &str {
        let at = svg.find("viewBox=\"").unwrap() + "viewBox=\"".len();
        svg[at..].split('"').next().unwrap()
    }

    #[test]
    fn substitute_follows_marker_indices_and_only_replaces_the_first_match() {
        let diagrams = Diagrams {
            rendered: vec!["<svg>甲</svg>".into(), "<svg>乙</svg>".into()],
            ..Diagrams::new()
        };
        let first = diagrams.marker(0);
        let second = diagrams.marker(1);
        let malformed = format!("ygg-mermaid-{}-00-end", diagrams.nonce);
        let html = format!("前{second}中{malformed}{first}后{first}");
        assert_eq!(
            diagrams.substitute(html),
            format!("前<svg>乙</svg>中{malformed}<svg>甲</svg>后{first}")
        );
    }

    #[test]
    fn diagram_cache_uses_the_source_and_document_ordinal() {
        for source in [OVERLAP_FIXTURE, "flowchart LR\n  A[开始] --> B[结束]"] {
            for ordinal in [0, 1] {
                let expected = render_uncached(source, ordinal).unwrap();
                let first = render_diagram(source, ordinal).unwrap();
                assert_eq!(&*first, expected);
                assert!(Arc::ptr_eq(
                    &first,
                    &render_diagram(source, ordinal).unwrap()
                ));
            }
        }
    }

    #[test]
    fn pipeline_inlines_both_variants_after_sanitize() {
        let html = render_markdown_enhanced(SIMPLE).html;
        assert!(
            html.contains(r#"<figure class="mermaid-diagram">"#),
            "{html}"
        );
        assert!(html.contains(r#"class="mermaid-light""#));
        assert!(html.contains(r#"class="mermaid-dark""#));
        assert_eq!(html.matches("<svg").count(), 2);
        assert!(
            html.matches("<style").count() >= 2,
            "SVG 样式被 sanitizer 剥掉"
        );
        assert!(!html.contains("ygg-mermaid-"));
        assert_eq!(
            html,
            render_markdown_enhanced(SIMPLE).html,
            "渲染结果须确定"
        );
    }

    #[test]
    fn invalid_diagram_degrades_to_source() {
        let html = render_markdown_enhanced("```mermaid\n这不是图表 <b>\n```").html;
        // 与普通代码块一样保留围栏内容末尾的换行；源码经转义。
        assert!(
            html.contains("<pre class=\"mermaid-error\"><code>这不是图表 &lt;b&gt;\n</code></pre>"),
            "{html}"
        );
        assert!(!html.contains("mermaid-diagram"));
    }

    #[test]
    fn overlapping_clusters_get_wider_spacing_and_lifted_titles() {
        let inner = render_diagram(OVERLAP_FIXTURE, 0).unwrap();
        let (light, dark) = split_variants(&inner);
        assert!(!svg::has_cluster_overlap(light));
        assert!(!svg::has_cluster_overlap(dark));
        assert_eq!(view_box(light), view_box(dark));
        for variant in [light, dark] {
            for group in variant.split(r#"<g class="clusters">"#).skip(1) {
                if let Some(at) = group.find(r#"<g class="cluster-label""#) {
                    assert!(
                        !group[at..].contains(r#"<g class="cluster" id="#),
                        "子图标题之后不应再有子图底框"
                    );
                }
            }
        }
    }

    /// 时序图各消息标签的 (文字, y)。
    fn message_labels(svg: &str) -> Vec<(&str, f64)> {
        svg.match_indices("<text ")
            .filter_map(|(at, _)| {
                let open_end = at + svg[at..].find('>')?;
                let open = &svg[at..open_end];
                if !open.contains(r#"class="messageText""#) {
                    return None;
                }
                let y = &open[open.find(r#" y=""#)? + r#" y=""#.len()..];
                let y = y[..y.find('"')?].parse().ok()?;
                let text = &svg[open_end + 1..open_end + svg[open_end..].find("</text>")?];
                Some((text, y))
            })
            .collect()
    }

    #[test]
    fn self_message_labels_move_up_others_stay() {
        const SEQ: &str =
            "sequenceDiagram\n  autonumber\n  A->>B: 普通消息\n  B->>B: 自调用<br/>第二行\n  B->>A: 返回\n";
        let raw = render_one(false, None, SEQ, "t").unwrap();
        let before = message_labels(&raw);
        let fixed = svg::finish(&raw, "");
        let after = message_labels(&fixed);
        assert_eq!(before.len(), 4, "{before:?}");
        for ((text, y0), (_, y1)) in before.iter().zip(&after) {
            let lift = if matches!(*text, "自调用" | "第二行") {
                8.0
            } else {
                0.0
            };
            assert_eq!(y0 - y1, lift, "{text}");
        }
    }

    #[test]
    fn strip_dark_variants_keeps_light_svg() {
        let html = render_markdown_enhanced(SIMPLE).html;
        let stripped = strip_dark_variants(&html);
        assert!(!stripped.contains("mermaid-dark"));
        assert!(!stripped.contains(r#"-d""#));
        let light_start = html.find(r#"<div class="mermaid-light">"#).unwrap();
        let light_end = html.find(r#"<div class="mermaid-dark">"#).unwrap();
        assert!(stripped.contains(&html[light_start..light_end]));
        assert!(stripped.ends_with("</figure>"), "{stripped}");
        assert!(matches!(
            strip_dark_variants("<p>无图</p>"),
            Cow::Borrowed(_)
        ));
    }
}
