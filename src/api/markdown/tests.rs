use super::*;

fn assert_has(html: &str, needles: &[&str]) {
    for n in needles {
        assert!(html.contains(n), "未找到 `{n}`：{html}");
    }
}

fn assert_lacks(html: &str, needles: &[&str]) {
    for n in needles {
        assert!(!html.contains(n), "不应出现 `{n}`：{html}");
    }
}

#[test]
fn render_markdown_tables_and_heading_math() {
    let r = render_markdown_enhanced("| A | B |\n|---|---|\n| 1 | 2 |\n");
    assert_has(&r.html, &[r#"<div class="table-wrap">"#, "<table>"]);

    // 表格单元格含行内公式或脚注引用时不得把后续 <td> 误渲染为 <th>。
    let r = render_markdown_enhanced(
        "| 名 | 式 |\n|---|---|\n| a | $R_s=1$ |\n| b | $\\tfrac{1}{2}$ |\n| c | tail |\n",
    );
    let tbody = &r.html[r.html.find("<tbody>").expect("应有 tbody")..];
    assert_lacks(tbody, &["<th", "</th>"]);
    assert_eq!(tbody.matches("<td").count(), 6, "{}", r.html);
    assert_has(tbody, &["katex"]);

    let r = render_markdown_enhanced("| A | B |\n|---|---|\n| x[^n] | $1+1$ |\n\n[^n]: note\n");
    let tbody = &r.html[r.html.find("<tbody>").expect("应有 tbody")..];
    assert_lacks(tbody, &["<th", "</th>"]);

    let r = render_markdown_enhanced("## 公式 $E=mc^2$ 标题\n\n正文\n");
    let h2_start = r.html.find("<h2").expect("应有 h2");
    let h2_end = r.html.find("</h2>").expect("应有 </h2>");
    let katex_pos = r.html.find("katex").expect("公式应渲染");
    assert!(h2_start < katex_pos && katex_pos < h2_end, "{}", r.html);
}

#[test]
fn clean_html_sanitizes_and_preserves_safe_attrs() {
    assert_eq!(
        clean_html("<p>Hello <strong>world</strong></p>"),
        "<p>Hello <strong>world</strong></p>"
    );
    let xss = clean_html("<script>alert('xss')</script><p>safe</p>");
    assert_lacks(&xss, &["script"]);
    assert_has(&xss, &["safe"]);
    assert_has(
        &clean_html(r#"<h2 id="my-heading">Title</h2>"#),
        &[r#"id="my-heading""#],
    );
    assert_has(
        &clean_html(r#"<span class="highlight">text</span>"#),
        &[r#"class="highlight""#],
    );
}

#[test]
fn render_markdown_basics_headings_and_toc() {
    let empty = render_markdown_enhanced("");
    assert_eq!((empty.html.as_str(), empty.toc_html.as_str()), ("", ""));

    let p = render_markdown_enhanced("Hello **world**");
    assert_has(&p.html, &["<strong>world</strong>"]);
    assert!(p.toc_html.is_empty());

    let h = render_markdown_enhanced("## My Heading\n\nSome text.");
    assert_has(&h.toc_html, &["My Heading"]);
    assert_has(&h.html, &[r#"id="my-heading""#]);

    let dup = render_markdown_enhanced("## 用法\n\n## 用法\n\n## FAQ?\n\n## FAQ!");
    for id in ["yong-fa", "yong-fa-1", "faq", "faq-1"] {
        assert_eq!(dup.html.matches(&format!("id=\"{id}\"")).count(), 1, "{id}");
        assert!(dup.toc_html.contains(&format!("href=\"#{id}\"")), "{id}");
    }
}

#[test]
fn render_markdown_code_and_runnable_blocks() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "```rust\nfn main() {}\n```",
            &[
                r#"<pre><code class="language-rust">"#,
                r#"<span class="entity name function rust">main</span>"#,
                r#"<span class="storage type function rust">fn</span>"#,
            ],
            &[],
        ),
        (
            "```\nplain text\n```",
            &["<pre><code>", "plain text"],
            &[r#"class="language-"#],
        ),
        (
            "```python runnable\ndef f():\n    pass\n```",
            &[],
            &["text plain"],
        ),
        (
            "```python runnable\nprint('hi')\n```",
            &[
                r#"data-runnable="true""#,
                r#"data-lang="python""#,
                r#"data-overrides="""#,
                r#"data-source="print(&#x27;hi&#x27;)"#,
                r#"<code class="language-python">"#,
            ],
            &[],
        ),
        (
            r#"```node runnable {"timeout_secs":10,"memory_mb":512,"allow_network":false,"cpu_cores":1.0,"output_bytes":1024}
console.log(1)
```"#,
            &[
                r#"data-lang="node""#,
                "data-overrides=\"{&quot;cpu_cores&quot;:1.0",
            ],
            &[r#"data-overrides="{"timeout""#],
        ),
        (
            "```bun runnable\nconsole.log('hi')\n```",
            &[r#"data-lang="bun""#],
            &[],
        ),
        ("```ruby runnable\nputs 'hi'\n```", &[], &["data-runnable"]),
        (
            "```python\nprint(1)\n```",
            &[r#"<pre><code class="language-python">"#],
            &["data-runnable"],
        ),
        (
            "```html\n<script>alert(1)</script>\n```",
            &[
                r#"<pre><code class="language-html">"#,
                r#"<span class="variable function js">alert</span>"#,
                r#"<span class="constant numeric js">1</span>"#,
            ],
            &["<script>"],
        ),
        (
            "![alt](data:image/svg+xml,%3csvg%3e%3c/svg%3e)",
            &[r#"alt="alt""#],
            &["data:image/svg+xml"],
        ),
        (
            "- [ ] 未完成\n- [x] 已完成\n",
            &[r#"type="checkbox""#, "checked", "未完成", "已完成"],
            &[],
        ),
    ];
    for (md, must_have, must_lack) in cases {
        let html = &render_markdown_enhanced(md).html;
        assert_has(html, must_have);
        assert_lacks(html, must_lack);
    }

    for (alias, canonical) in [
        ("js", "node"),
        ("javascript", "node"),
        ("rs", "rust"),
        ("ts", "bun"),
        ("typescript", "bun"),
        ("JavaScript", "node"),
        ("TypeScript", "bun"),
    ] {
        let html =
            &render_markdown_enhanced(&format!("```{alias} runnable\nconsole.log(1)\n```")).html;
        assert_has(html, &[&format!(r#"data-lang="{canonical}""#)]);
        assert_lacks(html, &[&format!(r#"data-lang="{alias}""#)]);
    }
}

#[test]
fn render_markdown_footnotes() {
    let basic = &render_markdown_enhanced("正文[^a]\n\n[^a]: 脚注内容\n").html;
    assert_has(
        basic,
        &[
            r#"<sup class="fn-ref" id="fnref:a-1">"#,
            r##"href="#fn:a""##,
            r#"role="doc-noteref""#,
            r#"<aside class="footnote-definition" id="fn:a""#,
            r#"role="doc-footnote""#,
            "↩",
            r#"role="doc-backlink""#,
            r##"href="#fnref:a-1""##,
            "脚注内容",
        ],
    );
    assert_lacks(basic, &[r#"<div class="footnote-definition""#]);

    let multi = &render_markdown_enhanced("第一处[^x]，第二处[^x]，第三处[^x]\n\n[^x]: 注\n").html;
    assert_eq!(multi.matches(r#"class="fn-backref""#).count(), 3, "{multi}");
    assert_has(
        multi,
        &[
            r#"id="fnref:x-1""#,
            r#"id="fnref:x-2""#,
            r#"id="fnref:x-3""#,
            r#">↩</a>"#,
            r#"↩<sup class="fn-backref-num">2</sup>"#,
            r#"↩<sup class="fn-backref-num">3</sup>"#,
            r##"href="#fnref:x-1""##,
            r##"href="#fnref:x-2""##,
            r##"href="#fnref:x-3""##,
        ],
    );

    // 编号按正文引用顺序分配，与定义顺序无关。
    let ordered =
        &render_markdown_enhanced("先引用第二个[^b]，再第一个[^a]\n\n[^a]: A注\n\n[^b]: B注\n")
            .html;
    for (id, number) in [("b", 1), ("a", 2)] {
        let (_, reference) = ordered.split_once(&format!("id=\"fnref:{id}-1\"")).unwrap();
        let (reference, _) = reference.split_once("</sup>").unwrap();
        assert_has(reference, &[&format!("aria-label=\"脚注 {number}\"")]);
        assert_has(ordered, &[&format!("id=\"fn:{id}\"")]);
    }

    let safe = &render_markdown_enhanced("引文[^my note]\n\n[^my note]: 内容\n").html;
    assert_has(safe, &[r##"href="#fn:my-note""##, r#"id="fn:my-note""#]);
    assert_lacks(safe, &["fn:my note"]);

    let dangling = &render_markdown_enhanced("这个[^missing]没有定义\n").html;
    assert_has(dangling, &["[^missing]"]);
    assert_lacks(dangling, &["fn-ref", "footnote-definition"]);

    let gfm = &render_markdown_enhanced("正文[^g]\n\n[^g]: 脚注第一行\n独立段落\n").html;
    assert_has(gfm, &[r#"id="fn:g""#, "独立段落"]);
    let gfm = &render_markdown_enhanced("正文[^g]\n\n[^g]: 脚注第一行\n\n独立段落\n").html;
    assert_has(gfm, &[r#"id="fn:g""#, "<p>独立段落</p>"]);
}

#[test]
fn render_markdown_math() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("公式 $E = mc^2$ 很重要", &["katex", "公式", "很重要"], &[]),
        (
            "给定温度 $T$（开尔文），峰值波长由维恩位移定律 $\\lambda_{\\max} = b/T$ 决定（$b \\approx 2.898\\times10^{-3}\\,\\text{m·K}$）。",
            &["⋅"],
            &["#cc0000"],
        ),
        ("$$\\frac{a}{b}$$", &["math-display", "katex-display"], &[]),
        (
            "$$\\sqrt{\\pi} + \\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$$",
            &["<svg", "<path"],
            &[],
        ),
        ("## 勾股 $a^2 + b^2 = c^2$ 定理", &["katex"], &["math-display"]),
        ("正常文本 $\\undefinedmacro{$ 后续文本", &["正常文本", "后续文本"], &[]),
    ];
    for (md, must_have, must_lack) in cases {
        let html = &render_markdown_enhanced(md).html;
        assert_has(html, must_have);
        assert_lacks(html, must_lack);
    }
}

#[test]
fn render_markdown_fast_path_and_opaque_xss_equivalence() {
    // 1. 无原始 HTML 快速路径必须过滤危险链接/图片协议、转义围栏语言并剥离表格对齐 style。
    let md = concat!(
        "## 标题 <script> & \"quote\"\n\n",
        "[坏链](javascript:alert(1)) [好链](https://example.com \"t\\\"1\") [邮](mailto:a@b.com)\n\n",
        "![坏图](javascript:alert(1)) ![外图](https://example.com/a.png \"图\")\n\n",
        "| 左 | 右 |\n| :--- | ---: |\n| 1 | 2 |\n\n",
        "```\"onclick=\"alert(1)\nlet x = 1;\n```\n"
    );
    let rendered = render_markdown_enhanced(md).html;
    assert_lacks(
        &rendered,
        &["javascript:", "<script>", "text-align", "onclick=\"alert"],
    );
    assert_has(
        &rendered,
        &[
            r#"<a rel="noopener noreferrer">坏链</a>"#,
            r#"href="https://example.com""#,
            r#"rel="noopener noreferrer""#,
            r#"href="mailto:a@b.com""#,
            r#"<img alt="坏图" />"#,
            r#"<div class="table-wrap">"#,
        ],
    );
    // 快速路径产出的 HTML 再过一次 clean_html 应保持稳定（无残留不安全属性或标签）。
    assert_eq!(rendered, clean_html(&rendered));

    // 2. 含原始 HTML 路径：事件属性剥离、脚本清除，且未闭合属性不会导致占位符属性逃逸。
    let raw_xss = concat!(
        "<div onclick=\"alert(1)\">\n\n",
        "```rust\nfn safe() {}\n```\n\n",
        "</div>\n\n",
        "<script>alert(1)</script>\n\n",
        "<table summary='prefix\n\n$E=mc^2$\n\n'><tr><td>ok</td></tr></table>\n"
    );
    let out = render_markdown_enhanced(raw_xss).html;
    assert_lacks(&out, &["onclick", "<script>", "alert(1)", "katex"]);
    assert_has(&out, &["entity name function rust", "safe", "ok"]);
}

#[test]
fn markdown_guards_double_query_math_toc_and_footnote_id_collisions() {
    let img = render_markdown_enhanced("![alt](/uploads/2026/a.webp?v=1)");
    assert_lacks(&img.html, &["?v=1?w="]);
    assert_has(
        &img.html,
        &["/uploads/2026/a.webp?w=20", "/uploads/2026/a.webp?w=800"],
    );

    let math_heading = render_markdown_enhanced("## $E=mc^2$");
    assert_has(&math_heading.toc_html, &["E=mc^2"]);

    let fn_collision =
        render_markdown_enhanced("ref1[^a b] ref2[^a-b]\n\n[^a b]: first\n\n[^a-b]: second\n");
    assert_eq!(fn_collision.html.matches(r#"id="fn:a-b""#).count(), 1);
    assert_eq!(fn_collision.html.matches(r#"id="fn:a-b-2""#).count(), 1);
}
