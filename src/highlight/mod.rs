//! 语法高亮模块。
//!
//! 高频语言优先使用单遍字节扫描的快速词法器（[`fast`]），小众语言回退到 `syntect`，
//! 两者均输出 spaced CSS class 风格，与 `public/highlight.css` 的亮/暗主题规则配套。

mod fast;

pub mod server {
    use std::sync::LazyLock;

    use syntect::html::{ClassStyle, ClassedHTMLGenerator};
    use syntect::parsing::{SyntaxDefinition, SyntaxSet};
    use syntect::util::LinesWithEndings;

    /// 编译期内嵌的自定义语法定义（文件名 stem → .sublime-syntax 内容）。
    ///
    /// 生产镜像为 `FROM scratch`，无运行时 `syntaxes/` 目录，故编译期嵌入；
    /// 与 `syntaxes/` 目录的一致性由 `custom_syntax_list_matches_directory` 保证。
    pub(crate) const CUSTOM_SYNTAXES: &[(&str, &str)] = &[
        ("JSX", include_str!("../../syntaxes/JSX.sublime-syntax")),
        (
            "Kotlin",
            include_str!("../../syntaxes/Kotlin.sublime-syntax"),
        ),
        ("Swift", include_str!("../../syntaxes/Swift.sublime-syntax")),
        ("TOML", include_str!("../../syntaxes/TOML.sublime-syntax")),
        ("TSX", include_str!("../../syntaxes/TSX.sublime-syntax")),
        (
            "TypeScript",
            include_str!("../../syntaxes/TypeScript.sublime-syntax"),
        ),
        ("Vue", include_str!("../../syntaxes/Vue.sublime-syntax")),
        ("WGSL", include_str!("../../syntaxes/WGSL.sublime-syntax")),
        ("Zig", include_str!("../../syntaxes/Zig.sublime-syntax")),
    ];

    /// 全局语法集合，懒加载时合并内置语法与内嵌的自定义语法。
    pub(crate) static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(|| {
        let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
        for (name, src) in CUSTOM_SYNTAXES {
            match SyntaxDefinition::load_from_str(src, true, Some(name)) {
                Ok(def) => {
                    builder.add(def);
                }
                Err(e) => tracing::warn!("Failed to load embedded syntax {}: {:?}", name, e),
            }
        }
        let built = builder.build();
        tracing::info!(
            "SyntaxSet built: {} syntaxes, swift={:?}",
            built.syntaxes().len(),
            built.find_syntax_by_extension("swift").map(|s| &s.name)
        );
        built
    });

    /// 根据语言标识查找对应的语法定义。
    ///
    /// 依次尝试：扩展名、语法名称、小写扩展名/名称、常用别名映射。
    /// 如果全部失败，则回退到纯文本语法。
    fn find_syntax(lang: Option<&str>) -> &'static syntect::parsing::SyntaxReference {
        let ss = &*SYNTAX_SET;
        if let Some(lang) = lang {
            if !lang.is_empty() {
                // 尝试按扩展名匹配
                if let Some(s) = ss.find_syntax_by_extension(lang) {
                    return s;
                }
                // 尝试按语法名称匹配
                if let Some(s) = ss.find_syntax_by_name(lang) {
                    return s;
                }
                // 小写扩展名再匹配一次（部分语言的扩展名习惯小写）
                let lower = lang.to_lowercase();
                if lower != lang {
                    if let Some(s) = ss.find_syntax_by_extension(&lower) {
                        return s;
                    }
                }
                // 大小写不敏感的语法名称匹配（syntect 的语法名通常首字母大写，如 Haskell）
                if let Some(s) = ss
                    .syntaxes()
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(lang))
                {
                    return s;
                }
                // 常用语言别名映射表
                let aliases: &[(&str, &str)] = &[
                    ("rust", "rs"),
                    ("js", "js"),
                    ("javascript", "js"),
                    ("typescript", "ts"),
                    // bun 运行器跑的是 TypeScript，归一化后用 ts 语法高亮。
                    ("bun", "ts"),
                    ("py", "py"),
                    ("python", "py"),
                    ("rb", "rb"),
                    ("ruby", "rb"),
                    ("sh", "sh"),
                    ("bash", "sh"),
                    ("yaml", "yaml"),
                    ("yml", "yaml"),
                    ("md", "md"),
                    ("markdown", "md"),
                    ("kotlin", "kt"),
                    ("swift", "swift"),
                    ("golang", "go"),
                    // Vue SFC:file_extensions 已含 vue,此条兜底大写 ```Vue 等边界。
                    ("vue", "vue"),
                ];
                for &(from, to) in aliases {
                    // 别名比较同样不区分大小写，保证 "RUST" 与 "rust" 等价。
                    if lang.eq_ignore_ascii_case(from) {
                        if let Some(s) = ss.find_syntax_by_extension(to) {
                            return s;
                        }
                    }
                }
            }
        }
        ss.find_syntax_by_extension("txt")
            .or_else(|| ss.find_syntax_by_name("Plain Text"))
            .expect("no plain text syntax")
    }

    /// 对给定代码字符串按指定语言进行高亮，返回 HTML 字符串。
    ///
    /// 输出使用 spaced CSS class 风格，便于与 `highlight.css` 中的选择器匹配。
    pub fn highlight_code(code: &str, lang: Option<&str>) -> String {
        let trimmed = code.trim();
        if let Some(fast_html) = super::fast::try_highlight(trimmed, lang) {
            return fast_html;
        }
        let syntax = find_syntax(lang);
        let ss = &*SYNTAX_SET;
        let mut generator =
            ClassedHTMLGenerator::new_with_class_style(syntax, ss, ClassStyle::Spaced);

        // 逐行解析，出错时记录警告并继续
        for line in LinesWithEndings::from(trimmed) {
            if let Err(e) = generator.parse_html_for_line_which_includes_newline(line) {
                tracing::warn!("syntect parse error: {:?}", e);
            }
        }

        generator.finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::server::*;

    #[test]
    fn custom_syntax_list_matches_directory() {
        // CUSTOM_SYNTAXES 必须与 syntaxes/ 目录下的 .sublime-syntax 文件一一对应，
        // 防止新增/删除语法文件后忘记同步内嵌列表（仿 migrations 数组的编译期校验）。
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/syntaxes");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("syntaxes/ 目录应存在")
            .filter_map(|e| {
                let p = e.ok()?.path();
                if p.extension()? == "sublime-syntax" {
                    Some(p.file_stem()?.to_string_lossy().into_owned())
                } else {
                    None
                }
            })
            .collect();
        on_disk.sort();
        let mut embedded: Vec<&str> = CUSTOM_SYNTAXES.iter().map(|(name, _)| *name).collect();
        embedded.sort();
        assert_eq!(embedded, on_disk, "CUSTOM_SYNTAXES 与 syntaxes/ 目录不一致");
    }

    #[test]
    fn custom_syntaxes_are_loaded() {
        // 内嵌语法必须真正进入 SyntaxSet（守护生产环境回退纯文本的回归）。
        for (name, _) in CUSTOM_SYNTAXES {
            let lower = name.to_lowercase();
            assert!(
                SYNTAX_SET.find_syntax_by_name(name).is_some()
                    || SYNTAX_SET.find_syntax_by_extension(&lower).is_some(),
                "自定义语法 {} 未加载",
                name
            );
        }
    }

    #[test]
    fn highlight_code_cases() {
        const PLAIN: &str = r#"<span class="text plain">"#;
        // (case, code, lang, 每组至少命中其一的子串, 禁止出现的子串)
        type Case = (
            &'static str,
            &'static str,
            Option<&'static str>,
            &'static [&'static [&'static str]],
            &'static [&'static str],
        );
        let cases: &[Case] = &[
            (
                "rust_fn",
                "fn main() {}",
                Some("rust"),
                &[
                    &[r#"<span class="storage type function rust">fn</span>"#],
                    &[r#"<span class="entity name function rust">main</span>"#],
                ],
                &[],
            ),
            (
                "rust_let_numeric",
                "let x = 1;",
                Some("rust"),
                &[
                    &[r#"<span class="storage type rust">let</span>"#],
                    &[r#"<span class="constant numeric integer decimal rust">1</span>"#],
                ],
                &[],
            ),
            (
                "rust_trims_whitespace",
                "  \nfn main() {}\n  ",
                Some("rust"),
                &[&[r#"<span class="storage type function rust">fn</span>"#]],
                &[],
            ),
            (
                "js_alias",
                "console.log('hi')",
                Some("js"),
                &[
                    &[r#"<span class="support type object console js">console</span>"#],
                    &[r#"<span class="support function console js">log</span>"#],
                ],
                &[],
            ),
            (
                "python_alias",
                "print('hi')",
                Some("python"),
                &[&[r#"<span class="support function builtin python">print</span>"#]],
                &[],
            ),
            (
                "unknown_brainfuck",
                "some text",
                Some("brainfuck"),
                &[&[r#"<span class="text plain">some text</span>"#]],
                &[],
            ),
            (
                "none_lang",
                "plain text",
                None,
                &[&[r#"<span class="text plain">plain text</span>"#]],
                &[],
            ),
            (
                "unknown_xyz",
                "hello world",
                Some("totally-not-a-language-xyz"),
                &[&["hello world"]],
                &[],
            ),
            ("empty_lang", "just text", Some(""), &[&["just text"]], &[]),
            (
                "haskell_full_name",
                "factorial :: Integer -> Integer\nfactorial 0 = 1",
                Some("haskell"),
                &[&["source haskell"]],
                &[PLAIN],
            ),
            ("bash_alias", "echo hello", Some("bash"), &[&["span"]], &[]),
            (
                "swift_kw_func",
                "import Foundation\nfunc greet(person: String) -> String {\n    return \"Hi\"\n}",
                Some("swift"),
                &[&["keyword"], &["name function", "variable function"]],
                &[],
            ),
            (
                "swift_types_strings",
                "let count: Int = 42\nlet name = \"hello\"",
                Some("swift"),
                &[&["support type", "entity name type"], &["string"]],
                &[],
            ),
            (
                "ts_kw_types",
                "interface User { name: string; }\nconst x: number = 42;",
                Some("typescript"),
                &[&["keyword"], &["support type", "entity name type"]],
                &[],
            ),
            (
                "zig_kw_fn",
                "const std = @import(\"std\");\npub fn main() void {}",
                Some("zig"),
                &[&["keyword"], &["name function"], &["builtin", "support function"]],
                &[],
            ),
            (
                "zig_types_strings",
                "const x: u32 = 0xFF;\nconst s = \"hello\"",
                Some("zig"),
                &[&["support type", "keyword"], &["string"], &["numeric"]],
                &[],
            ),
            (
                "vue_sfc",
                "<template>\n  <div class=\"hello\" @click=\"onClick\">{{ message }}</div>\n</template>\n\n<script setup>\nimport { ref } from 'vue'\nconst message = ref('Hello Vue!')\n</script>\n\n<style scoped>\n.hello { color: #42b983; }\n</style>",
                Some("vue"),
                &[
                    &["entity name tag"],
                    &["source js"],
                    &["source css"],
                    &["entity other attribute-name"],
                ],
                &[PLAIN],
            ),
            (
                "vue_lang_ts",
                "<script lang=\"ts\">\nconst x: number = 42\n</script>",
                Some("vue"),
                &[&["source ts"]],
                &[],
            ),
            (
                "json",
                r#"{"mcpServers": {"yggdrasil": {"type": "http"}}}"#,
                Some("json"),
                &[&["<span"]],
                &[PLAIN],
            ),
            (
                "toml",
                "[package]\nname = \"yggdrasil\"\nversion = \"1.0\"\nedition = 2021\n\n[dependencies]\nsyntect = { version = \"5\", features = [\"html\"] }\npublished = true\n# a comment",
                Some("toml"),
                &[
                    &[r#"<span class="source toml">"#],
                    &["entity name section"],
                    &["string unquoted"],
                    &["string quoted double"],
                    &["constant numeric"],
                    &["constant language boolean"],
                    &["comment line number-sign"],
                ],
                &[PLAIN],
            ),
            (
                "wgsl",
                "@vertex\nfn vs_main(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {\n  let x: f32 = 1.5;\n  return vec4<f32>(pos, x);\n}\n// comment\nstruct Uniforms { m: mat4x4<f32> }",
                Some("wgsl"),
                &[
                    &[r#"<span class="source wgsl">"#],
                    &["entity name attribute"],
                    &["keyword other fn"],
                    &["storage type"],
                    &["constant numeric float"],
                    &["constant numeric decimal"],
                    &["keyword control"],
                    &["keyword declaration struct"],
                    &["entity name type"],
                    &["comment line double-slash"],
                    &["variable other"],
                ],
                &[PLAIN],
            ),
        ];

        for &(name, code, lang, must_any, must_not) in cases {
            let result = highlight_code(code, lang);
            for group in must_any {
                assert!(
                    group.iter().any(|needle| result.contains(needle)),
                    "case {name}: 缺少 {group:?}, got: {result}"
                );
            }
            for forbidden in must_not {
                assert!(
                    !result.contains(forbidden),
                    "case {name}: 不应包含 {forbidden}, got: {result}"
                );
            }
        }
    }

    #[test]
    fn highlight_code_aliases_and_case_folding() {
        let cases = [
            (
                "rust_upper",
                "fn main() {}",
                "rust",
                "RUST",
                Some(r#"<span class="storage type function rust">fn</span>"#),
            ),
            ("golang", "package main", "golang", "go", Some("span")),
            (
                "ts",
                "const x: number = 1;",
                "ts",
                "typescript",
                Some("keyword"),
            ),
            (
                "vue_upper",
                "<template><p>{{ msg }}</p></template>",
                "vue",
                "Vue",
                None,
            ),
            ("bun", "const x: number = 1;", "bun", "ts", Some("<span")),
            (
                "bash",
                "claude mcp add --transport http yggdrasil https://example.com/mcp",
                "bash",
                "sh",
                Some("<span"),
            ),
            (
                "toml_upper",
                "[package]\nname = \"x\"",
                "toml",
                "TOML",
                Some(r#"<span class="source toml">"#),
            ),
            (
                "wgsl_upper",
                "@compute @workgroup_size(1)\nfn main() {}",
                "wgsl",
                "WGSL",
                Some(r#"<span class="source wgsl">"#),
            ),
        ];
        for (name, code, lang_a, lang_b, expected) in cases {
            let a = highlight_code(code, Some(lang_a));
            let b = highlight_code(code, Some(lang_b));
            assert_eq!(a, b, "case {name}: {lang_a} 与 {lang_b} 输出应一致");
            if let Some(needle) = expected {
                assert!(a.contains(needle), "case {name}: 缺少 {needle}, got: {a}");
            }
        }
    }

    #[test]
    fn highlight_code_edge_cases() {
        assert!(highlight_code("", None).is_empty());
        assert!(!highlight_code("key: value", Some("yml")).is_empty());

        let multi = highlight_code("fn a() {}\nfn b() {}", Some("rust"));
        assert_eq!(
            multi
                .matches(r#"<span class="storage type function rust">fn</span>"#)
                .count(),
            2
        );

        // 函数定义与调用配色不同（定义用 clay，调用退为灰），scope 必须分开。
        let script = "function setup() {}\nconst run = () => setup();\nclass A { load(): void { if (ok(x)) {} } }";
        for lang in ["ts", "tsx", "jsx"] {
            let result = highlight_code(script, Some(lang));
            for name in ["setup", "run", "load"] {
                assert!(
                    result.contains(&format!(r#"entity name function {lang}">{name}</span>"#)),
                    "{lang} 函数定义 {name} 未识别: {result}"
                );
            }
            for name in ["setup", "ok"] {
                assert!(
                    result.contains(&format!(r#"variable function {lang}">{name}</span>"#)),
                    "{lang} 函数调用 {name} 未识别: {result}"
                );
            }
            assert!(
                result.contains(&format!(r#"keyword control {lang}">if</span>"#)),
                "{lang} 控制语句被识别为方法定义: {result}"
            );
        }

        let jsx = "const el = <Button title=\"save\" onClick={fn}>OK</Button>;";
        for lang in ["jsx", "tsx"] {
            let result = highlight_code(jsx, Some(lang));
            assert!(
                result.contains("entity name tag"),
                "{lang} JSX 标签名未识别: {result}"
            );
            assert!(
                result.contains("attribute"),
                "{lang} JSX 属性名未识别: {result}"
            );
        }
    }
}
