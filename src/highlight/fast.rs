//! 零正则、单遍字节扫描的快速语法高亮器。
//!
//! 覆盖站点高频语言，输出与 `public/highlight.css` 完全一致的 TextMate spaced class
//! 标记（`<span class="...">`），避免 `syntect` 的 `fancy-regex` 回溯开销。
//! 未覆盖的小众语言由调用方回退到 `syntect`。

use std::fmt::Write as _;

/// 尝试使用快速词法器高亮已 `trim()` 的代码；语言不受支持时返回 `None`，交给 `syntect`。
pub(super) fn try_highlight(code: &str, lang: Option<&str>) -> Option<String> {
    if code.is_empty() {
        return Some(String::new());
    }
    let Some(raw) = lang.filter(|s| !s.is_empty()) else {
        return Some(highlight_plain(code));
    };

    // 大小写不敏感归一到规范语言标识（避免堆分配）。
    let mut lower_buf = [0u8; 24];
    if raw.len() > lower_buf.len() {
        return None;
    }
    for (dst, src) in lower_buf.iter_mut().zip(raw.bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    let norm = std::str::from_utf8(&lower_buf[..raw.len()]).ok()?;

    let out = match norm {
        "txt" | "text" | "plain" | "plaintext" => highlight_plain(code),
        "json" | "jsonc" => highlight_json(code),
        "rust" | "rs" => highlight_clike(code, &RUST_SPEC),
        "wgsl" => highlight_clike(code, &WGSL_SPEC),
        "js" | "javascript" | "mjs" | "cjs" => highlight_clike(code, &JS_SPEC),
        "ts" | "typescript" | "mts" | "cts" | "bun" => highlight_clike(code, &TS_SPEC),
        "jsx" => highlight_clike(code, &JSX_SPEC),
        "tsx" => highlight_clike(code, &TSX_SPEC),
        "py" | "python" | "py3" => highlight_python(code),
        "go" | "golang" => highlight_clike(code, &GO_SPEC),
        "swift" => highlight_clike(code, &SWIFT_SPEC),
        "kt" | "kotlin" => highlight_clike(code, &KOTLIN_SPEC),
        "zig" => highlight_clike(code, &ZIG_SPEC),
        "c" | "h" => highlight_clike(code, &C_SPEC),
        "cpp" | "c++" | "cc" | "cxx" | "hpp" => highlight_clike(code, &CPP_SPEC),
        "toml" => highlight_toml(code),
        "yaml" | "yml" => highlight_yaml(code),
        "sh" | "bash" | "zsh" | "shell" => highlight_shell(code),
        "sql" => highlight_sql(code),
        "css" => highlight_css(code),
        "html" | "htm" | "xml" | "svg" => highlight_html(code, "text html basic"),
        "vue" => highlight_html(code, "source vue"),
        "diff" | "patch" => highlight_diff(code),
        _ => return None,
    };
    Some(out)
}

#[inline]
fn push_escaped(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        if last < i {
            out.push_str(&s[last..i]);
        }
        out.push_str(esc);
        last = i + 1;
    }
    if last < bytes.len() {
        out.push_str(&s[last..]);
    }
}

#[inline]
fn push_span(out: &mut String, class: &str, text: &str) {
    out.push_str("<span class=\"");
    out.push_str(class);
    out.push_str("\">");
    push_escaped(out, text);
    out.push_str("</span>");
}

#[inline]
fn push_span_suffix(out: &mut String, class: &str, suffix: &str, text: &str) {
    out.push_str("<span class=\"");
    out.push_str(class);
    out.push(' ');
    out.push_str(suffix);
    out.push_str("\">");
    push_escaped(out, text);
    out.push_str("</span>");
}

fn highlight_plain(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + 36);
    push_span(&mut out, "text plain", code);
    out
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

#[inline]
fn skip_spaces(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

#[inline]
fn scan_quoted(bytes: &[u8], start: usize, quote: u8, multiline: bool) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == quote {
            return i + 1;
        }
        if !multiline && b == b'\n' {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

#[inline]
fn scan_number(bytes: &[u8], start: usize) -> (usize, bool) {
    let mut i = start;
    let mut is_float = false;
    if bytes[i] == b'0'
        && i + 1 < bytes.len()
        && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
    {
        i += 2;
        while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
    } else {
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
            is_float = true;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
        }
        if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
            let mut j = i + 1;
            if j < bytes.len() && matches!(bytes[j], b'+' | b'-') {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_digit() {
                is_float = true;
                i = j + 1;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
            }
        }
    }
    // 数值类型后缀（如 Rust `3f32` / `0u64` / WGSL `1.5f` / `1u`）
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    (i, is_float)
}

#[inline]
fn scan_ident(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && is_ident_cont(bytes[i]) {
        i += 1;
    }
    i
}

#[inline]
fn scan_line_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

#[inline]
fn scan_block_comment(bytes: &[u8], start: usize, nested: bool) -> usize {
    let mut i = start + 2;
    let mut depth = 1usize;
    while i + 1 < bytes.len() {
        if nested && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

// =========================================================================
// JSON
// =========================================================================

fn highlight_json(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source json\">");
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let end = scan_quoted(bytes, i, b'"', false);
                let next = skip_ws(bytes, end);
                if next < bytes.len() && bytes[next] == b':' {
                    out.push_str("<span class=\"meta structure dictionary key json\">");
                    push_span(&mut out, "string quoted double json", &code[i..end]);
                    out.push_str("</span>");
                } else {
                    push_span(&mut out, "string quoted double json", &code[i..end]);
                }
                i = end;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                let end = scan_line_end(bytes, i + 2);
                push_span(&mut out, "comment line double-slash json", &code[i..end]);
                i = end;
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() => {
                let (end, _) = scan_number(bytes, i + 1);
                push_span(&mut out, "constant numeric json", &code[i..end]);
                i = end;
            }
            b'0'..=b'9' => {
                let (end, _) = scan_number(bytes, i);
                push_span(&mut out, "constant numeric json", &code[i..end]);
                i = end;
            }
            b't' if bytes[i..].starts_with(b"true")
                && !bytes.get(i + 4).is_some_and(|&b| is_ident_cont(b)) =>
            {
                push_span(&mut out, "constant language json", "true");
                i += 4;
            }
            b'f' if bytes[i..].starts_with(b"false")
                && !bytes.get(i + 5).is_some_and(|&b| is_ident_cont(b)) =>
            {
                push_span(&mut out, "constant language json", "false");
                i += 5;
            }
            b'n' if bytes[i..].starts_with(b"null")
                && !bytes.get(i + 4).is_some_and(|&b| is_ident_cont(b)) =>
            {
                push_span(&mut out, "constant language json", "null");
                i += 4;
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                let start = i;
                i += 1;
                push_span(&mut out, "punctuation json", &code[start..i]);
            }
            b' ' | b'\t' | b'\n' | b'\r' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[start..i]);
            }
            _ => {
                let start = i;
                i += 1;
                while i < bytes.len() && !bytes[i].is_ascii() {
                    i += 1;
                }
                push_escaped(&mut out, &code[start..i]);
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// 通用 C 系 / 现代编程语言词法器
// =========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum LangKind {
    Rust,
    Wgsl,
    Js,
    Ts,
    Jsx,
    Tsx,
    Go,
    Swift,
    Kotlin,
    Zig,
    C,
    Cpp,
}

struct CLikeSpec {
    kind: LangKind,
    scope: &'static str,
    nested_block_comments: bool,
    backtick_strings: bool,
    single_quote_strings: bool,
    jsx: bool,
    fn_kw: &'static str,
    type_decl_kws: &'static [&'static str],
    control_kws: &'static [&'static str],
    storage_kws: &'static [&'static str],
    primitive_types: &'static [&'static str],
    constants: &'static [&'static str],
}

const RUST_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Rust,
    scope: "rust",
    nested_block_comments: true,
    backtick_strings: false,
    single_quote_strings: false,
    jsx: false,
    fn_kw: "fn",
    type_decl_kws: &["struct", "enum", "trait", "union", "type"],
    control_kws: &[
        "if", "else", "match", "for", "in", "while", "loop", "break", "continue", "return",
        "where", "as", "use", "move", "await", "yield", "dyn",
    ],
    storage_kws: &[
        "let", "const", "static", "mut", "ref", "pub", "mod", "impl", "unsafe", "async", "extern",
        "crate", "super", "self",
    ],
    primitive_types: &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
        "f32", "f64", "bool", "char", "str", "Self",
    ],
    constants: &["true", "false"],
};

const WGSL_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Wgsl,
    scope: "wgsl",
    nested_block_comments: true,
    backtick_strings: false,
    single_quote_strings: false,
    jsx: false,
    fn_kw: "fn",
    type_decl_kws: &["struct", "alias"],
    control_kws: &[
        "if",
        "else",
        "for",
        "while",
        "loop",
        "break",
        "continue",
        "return",
        "switch",
        "case",
        "default",
        "discard",
        "continuing",
        "fallthrough",
    ],
    storage_kws: &[
        "let",
        "var",
        "const",
        "override",
        "uniform",
        "storage",
        "workgroup",
        "private",
        "function",
        "read",
        "write",
        "read_write",
        "enable",
        "diagnostic",
    ],
    primitive_types: &[
        "bool",
        "i32",
        "u32",
        "f32",
        "f16",
        "vec2",
        "vec3",
        "vec4",
        "vec2f",
        "vec3f",
        "vec4f",
        "vec2u",
        "vec3u",
        "vec4u",
        "vec2i",
        "vec3i",
        "vec4i",
        "mat2x2",
        "mat2x3",
        "mat2x4",
        "mat3x2",
        "mat3x3",
        "mat3x4",
        "mat4x2",
        "mat4x3",
        "mat4x4",
        "mat2x2f",
        "mat3x3f",
        "mat4x4f",
        "array",
        "ptr",
        "atomic",
        "sampler",
        "sampler_comparison",
        "texture_2d",
        "texture_3d",
        "texture_cube",
        "texture_storage_2d",
    ],
    constants: &["true", "false"],
};

const JS_CONTROL: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "return",
    "try",
    "catch",
    "finally",
    "throw",
    "new",
    "delete",
    "typeof",
    "void",
    "instanceof",
    "in",
    "of",
    "import",
    "export",
    "from",
    "as",
    "await",
    "yield",
    "with",
    "debugger",
];

const JS_STORAGE: &[&str] = &[
    "const",
    "let",
    "var",
    "async",
    "static",
    "get",
    "set",
    "extends",
    "super",
    "this",
    "implements",
    "readonly",
    "public",
    "private",
    "protected",
    "abstract",
    "override",
    "declare",
    "satisfies",
    "keyof",
    "infer",
    "is",
];

const JS_TYPES: &[&str] = &[
    "string",
    "number",
    "boolean",
    "void",
    "any",
    "unknown",
    "never",
    "object",
    "symbol",
    "bigint",
    "Promise",
    "Array",
    "Map",
    "Set",
    "Record",
    "Partial",
    "Required",
    "Readonly",
    "Pick",
    "Omit",
    "Date",
    "Error",
    "RegExp",
    "HTMLElement",
    "Uint8Array",
];

const JS_CONSTANTS: &[&str] = &["true", "false", "null", "undefined", "NaN", "Infinity"];

const JS_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Js,
    scope: "js",
    nested_block_comments: false,
    backtick_strings: true,
    single_quote_strings: true,
    jsx: false,
    fn_kw: "function",
    type_decl_kws: &["class", "interface", "type", "enum", "namespace"],
    control_kws: JS_CONTROL,
    storage_kws: JS_STORAGE,
    primitive_types: JS_TYPES,
    constants: JS_CONSTANTS,
};

const TS_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Ts,
    scope: "ts",
    ..JS_SPEC
};

const JSX_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Jsx,
    scope: "jsx",
    jsx: true,
    ..JS_SPEC
};

const TSX_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Tsx,
    scope: "tsx",
    jsx: true,
    ..JS_SPEC
};

const GO_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Go,
    scope: "go",
    nested_block_comments: false,
    backtick_strings: true,
    single_quote_strings: true,
    jsx: false,
    fn_kw: "func",
    type_decl_kws: &["type", "struct", "interface"],
    control_kws: &[
        "if",
        "else",
        "for",
        "range",
        "switch",
        "case",
        "default",
        "select",
        "break",
        "continue",
        "return",
        "go",
        "defer",
        "goto",
        "fallthrough",
        "package",
        "import",
    ],
    storage_kws: &["var", "const", "chan", "map"],
    primitive_types: &[
        "bool",
        "byte",
        "rune",
        "string",
        "error",
        "any",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
        "float32",
        "float64",
        "complex64",
        "complex128",
    ],
    constants: &["true", "false", "nil", "iota"],
};

const SWIFT_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Swift,
    scope: "swift",
    nested_block_comments: true,
    backtick_strings: false,
    single_quote_strings: false,
    jsx: false,
    fn_kw: "func",
    type_decl_kws: &[
        "struct",
        "class",
        "enum",
        "protocol",
        "actor",
        "typealias",
        "extension",
    ],
    control_kws: &[
        "if", "else", "guard", "switch", "case", "default", "for", "in", "while", "repeat",
        "break", "continue", "return", "throw", "throws", "rethrows", "try", "catch", "do",
        "defer", "where", "as", "is", "import", "await", "async",
    ],
    storage_kws: &[
        "let",
        "var",
        "static",
        "public",
        "private",
        "fileprivate",
        "internal",
        "open",
        "final",
        "override",
        "mutating",
        "nonmutating",
        "lazy",
        "weak",
        "unowned",
        "inout",
        "some",
        "any",
        "init",
        "deinit",
        "self",
        "Self",
        "super",
    ],
    primitive_types: &[
        "Int",
        "Int8",
        "Int16",
        "Int32",
        "Int64",
        "UInt",
        "Float",
        "Double",
        "Bool",
        "String",
        "Character",
        "Array",
        "Dictionary",
        "Set",
        "Optional",
        "Result",
        "Void",
        "Any",
        "Never",
    ],
    constants: &["true", "false", "nil"],
};

const KOTLIN_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Kotlin,
    scope: "kotlin",
    nested_block_comments: true,
    backtick_strings: false,
    single_quote_strings: true,
    jsx: false,
    fn_kw: "fun",
    type_decl_kws: &["class", "interface", "object", "enum", "typealias"],
    control_kws: &[
        "if", "else", "when", "for", "in", "while", "do", "break", "continue", "return", "try",
        "catch", "finally", "throw", "is", "as", "package", "import",
    ],
    storage_kws: &[
        "val",
        "var",
        "const",
        "data",
        "sealed",
        "open",
        "abstract",
        "override",
        "private",
        "protected",
        "public",
        "internal",
        "companion",
        "suspend",
        "inline",
        "lateinit",
        "by",
        "constructor",
        "init",
        "this",
        "super",
    ],
    primitive_types: &[
        "Int",
        "Long",
        "Short",
        "Byte",
        "Float",
        "Double",
        "Boolean",
        "Char",
        "String",
        "Unit",
        "Nothing",
        "Any",
        "List",
        "MutableList",
        "Map",
        "MutableMap",
        "Set",
        "Array",
        "Sequence",
    ],
    constants: &["true", "false", "null"],
};

const ZIG_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Zig,
    scope: "zig",
    nested_block_comments: false,
    backtick_strings: false,
    single_quote_strings: true,
    jsx: false,
    fn_kw: "fn",
    type_decl_kws: &["struct", "enum", "union", "error"],
    control_kws: &[
        "if",
        "else",
        "switch",
        "while",
        "for",
        "break",
        "continue",
        "return",
        "defer",
        "errdefer",
        "try",
        "catch",
        "orelse",
        "and",
        "or",
        "unreachable",
        "suspend",
        "resume",
        "async",
        "await",
        "nosuspend",
        "inline",
    ],
    storage_kws: &[
        "const",
        "var",
        "pub",
        "comptime",
        "extern",
        "export",
        "packed",
        "align",
        "volatile",
        "allowzero",
        "noalias",
        "threadlocal",
        "linksection",
        "test",
        "usingnamespace",
    ],
    primitive_types: &[
        "void",
        "bool",
        "noreturn",
        "type",
        "anytype",
        "anyerror",
        "anyopaque",
        "comptime_int",
        "comptime_float",
        "usize",
        "isize",
        "u8",
        "u16",
        "u32",
        "u64",
        "u128",
        "i8",
        "i16",
        "i32",
        "i64",
        "i128",
        "f16",
        "f32",
        "f64",
        "f128",
        "c_int",
        "c_uint",
        "c_char",
    ],
    constants: &["true", "false", "null", "undefined"],
};

const C_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::C,
    scope: "c",
    nested_block_comments: false,
    backtick_strings: false,
    single_quote_strings: true,
    jsx: false,
    fn_kw: "",
    type_decl_kws: &["struct", "enum", "union", "typedef"],
    control_kws: &[
        "if", "else", "switch", "case", "default", "for", "while", "do", "break", "continue",
        "return", "goto", "sizeof",
    ],
    storage_kws: &[
        "const", "static", "extern", "volatile", "inline", "register", "restrict", "auto",
        "signed", "unsigned",
    ],
    primitive_types: &[
        "void",
        "char",
        "short",
        "int",
        "long",
        "float",
        "double",
        "bool",
        "_Bool",
        "size_t",
        "ssize_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uintptr_t",
    ],
    constants: &["true", "false", "NULL"],
};

const CPP_SPEC: CLikeSpec = CLikeSpec {
    kind: LangKind::Cpp,
    scope: "c++",
    type_decl_kws: &[
        "struct",
        "class",
        "enum",
        "union",
        "typedef",
        "using",
        "namespace",
        "template",
    ],
    control_kws: &[
        "if",
        "else",
        "switch",
        "case",
        "default",
        "for",
        "while",
        "do",
        "break",
        "continue",
        "return",
        "goto",
        "try",
        "catch",
        "throw",
        "new",
        "delete",
        "sizeof",
        "co_await",
        "co_return",
        "co_yield",
    ],
    storage_kws: &[
        "const",
        "constexpr",
        "consteval",
        "static",
        "extern",
        "volatile",
        "inline",
        "virtual",
        "override",
        "final",
        "mutable",
        "explicit",
        "friend",
        "public",
        "private",
        "protected",
        "auto",
        "typename",
        "noexcept",
        "signed",
        "unsigned",
        "this",
    ],
    constants: &["true", "false", "nullptr", "NULL"],
    ..C_SPEC
};

/// 判断紧跟标识符后的 `=` 是否构成箭头函数赋值：`const name = (...) =>` 或 `const name = async (...) =>`。
fn looks_like_arrow_fn_assign(bytes: &[u8], after_ident: usize) -> bool {
    let mut i = skip_ws(bytes, after_ident);
    // 可选类型标注 `: (...) => ...` 略过到 `=`
    if i < bytes.len() && bytes[i] == b':' {
        let mut depth = 0i32;
        while i < bytes.len() {
            match bytes[i] {
                b'(' | b'[' | b'{' | b'<' => depth += 1,
                b')' | b']' | b'}' | b'>' => depth -= 1,
                b'=' if depth == 0 && bytes.get(i + 1) != Some(&b'>') => break,
                b';' | b'\n' if depth == 0 => return false,
                _ => {}
            }
            i += 1;
        }
    }
    if i >= bytes.len() || bytes[i] != b'=' || bytes.get(i + 1) == Some(&b'=') {
        return false;
    }
    i = skip_ws(bytes, i + 1);
    if bytes[i..].starts_with(b"async") && !bytes.get(i + 5).is_some_and(|&b| is_ident_cont(b)) {
        i = skip_ws(bytes, i + 5);
    }
    if i < bytes.len() && bytes[i] == b'<' {
        let mut depth = 1usize;
        i += 1;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'<' {
                depth += 1;
            } else if bytes[i] == b'>' {
                depth -= 1;
            }
            i += 1;
        }
        i = skip_ws(bytes, i);
    }
    if i < bytes.len() && bytes[i] == b'(' {
        let mut depth = 1usize;
        i += 1;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'\'' | b'"' | b'`' => {
                    i = scan_quoted(bytes, i, bytes[i], true);
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        i = skip_ws(bytes, i);
        // 可选返回类型 `: RetType =>`
        if i < bytes.len() && bytes[i] == b':' {
            i += 1;
            let mut depth = 0i32;
            while i < bytes.len() {
                if depth == 0 && bytes[i..].starts_with(b"=>") {
                    return true;
                }
                match bytes[i] {
                    b'(' | b'[' | b'{' | b'<' => depth += 1,
                    b')' | b']' | b'}' | b'>' => depth -= 1,
                    b';' | b'\n' if depth == 0 => return false,
                    _ => {}
                }
                i += 1;
            }
            return false;
        }
        return bytes[i..].starts_with(b"=>");
    }
    if i < bytes.len() && is_ident_start(bytes[i]) {
        i = scan_ident(bytes, i);
        i = skip_ws(bytes, i);
        return bytes[i..].starts_with(b"=>");
    }
    false
}

/// 判断 JS/TS 类方法定义：`name(...) {` 或 `name(...): ReturnType {`（排除 `if`/`for` 等控制关键字）。
fn looks_like_method_def(bytes: &[u8], after_ident: usize) -> bool {
    let mut i = skip_spaces(bytes, after_ident);
    if i < bytes.len() && bytes[i] == b'<' {
        let mut depth = 1usize;
        i += 1;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'<' {
                depth += 1;
            } else if bytes[i] == b'>' {
                depth -= 1;
            } else if bytes[i] == b'\n' {
                return false;
            }
            i += 1;
        }
        i = skip_spaces(bytes, i);
    }
    if i >= bytes.len() || bytes[i] != b'(' {
        return false;
    }
    let mut depth = 1usize;
    i += 1;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b'\'' | b'"' | b'`' => {
                i = scan_quoted(bytes, i, bytes[i], true);
                continue;
            }
            b'\n' => return false,
            _ => {}
        }
        i += 1;
    }
    i = skip_spaces(bytes, i);
    if i < bytes.len() && bytes[i] == b':' {
        i += 1;
        let mut depth = 0i32;
        while i < bytes.len() {
            match bytes[i] {
                b'{' if depth == 0 => return true,
                b'(' | b'[' | b'<' => depth += 1,
                b')' | b']' | b'>' => depth -= 1,
                b';' | b'\n' if depth == 0 => return false,
                _ => {}
            }
            i += 1;
        }
        return false;
    }
    i < bytes.len() && bytes[i] == b'{'
}

/// 扫描 JSX 开/闭标签 `<Tag attr="val" onClick={...}>` 或 `</Tag>`，成功返回推进后的字节位置。
fn try_scan_jsx_tag(code: &str, start: usize, scope: &str, out: &mut String) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut i = start + 1;
    let is_close = if i < bytes.len() && bytes[i] == b'/' {
        i += 1;
        true
    } else {
        false
    };
    if i >= bytes.len() || !bytes[i].is_ascii_alphabetic() {
        return None;
    }
    let tag_start = i;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.'))
    {
        i += 1;
    }
    let tag_end = i;
    if is_close {
        i = skip_ws(bytes, i);
        if i >= bytes.len() || bytes[i] != b'>' {
            return None;
        }
        push_span_suffix(out, "punctuation definition tag", scope, "</");
        push_span_suffix(out, "entity name tag", scope, &code[tag_start..tag_end]);
        push_span_suffix(out, "punctuation definition tag", scope, ">");
        return Some(i + 1);
    }

    // 区分泛型 `<T>` 和 JSX 标签：检查 `<Tag` 后是 `>`、`/>` 或空白+属性名。
    let next = skip_ws(bytes, tag_end);
    if next >= bytes.len() {
        return None;
    }
    let looks_jsx = bytes[next] == b'>'
        || (bytes[next] == b'/' && bytes.get(next + 1) == Some(&b'>'))
        || (next > tag_end && bytes[next].is_ascii_alphabetic());
    if !looks_jsx {
        return None;
    }
    // 验证能在合理距离内闭合 `>`，避免把比较表达式 `a < b` 误识别成 JSX。
    let mut probe = next;
    let mut brace_depth = 0usize;
    let mut found_gt = false;
    while probe < bytes.len() {
        match bytes[probe] {
            b'"' | b'\'' if brace_depth == 0 => {
                probe = scan_quoted(bytes, probe, bytes[probe], false);
                continue;
            }
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'>' if brace_depth == 0 => {
                found_gt = true;
                break;
            }
            b';' if brace_depth == 0 => return None,
            _ => {}
        }
        probe += 1;
    }
    if !found_gt {
        return None;
    }

    push_span_suffix(out, "punctuation definition tag", scope, "<");
    push_span_suffix(out, "entity name tag", scope, &code[tag_start..tag_end]);
    i = tag_end;
    while i <= probe {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let s = i;
                while i <= probe && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[s..i]);
            }
            b'/' if i + 1 == probe && bytes[probe] == b'>' => {
                push_span_suffix(out, "punctuation definition tag", scope, "/>");
                return Some(probe + 1);
            }
            b'>' if i == probe => {
                push_span_suffix(out, "punctuation definition tag", scope, ">");
                return Some(probe + 1);
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let s = i;
                while i < probe
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b':'))
                {
                    i += 1;
                }
                push_span_suffix(out, "entity other attribute-name", scope, &code[s..i]);
            }
            b'=' => {
                push_span_suffix(out, "punctuation", scope, "=");
                i += 1;
            }
            b'"' | b'\'' => {
                let end = scan_quoted(bytes, i, bytes[i], false);
                push_span_suffix(out, "string quoted double", scope, &code[i..end]);
                i = end;
            }
            b'{' => {
                let s = i;
                let mut depth = 1usize;
                i += 1;
                while i < probe && depth > 0 {
                    if bytes[i] == b'{' {
                        depth += 1;
                    } else if bytes[i] == b'}' {
                        depth -= 1;
                    }
                    i += 1;
                }
                push_span_suffix(out, "punctuation", scope, "{");
                if i > s + 2 {
                    push_escaped(out, &code[s + 1..i - 1]);
                }
                push_span_suffix(out, "punctuation", scope, "}");
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(out, &code[s..i]);
            }
        }
    }
    Some(probe + 1)
}

fn highlight_clike(code: &str, spec: &CLikeSpec) -> String {
    let bytes = code.as_bytes();
    let scope = spec.scope;
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source ");
    out.push_str(scope);
    out.push_str("\">");

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Expect {
        None,
        FnName,
        GoFnOrReceiver,
        TypeName,
        AfterDot,
        AfterConsoleDot,
    }

    let mut expect = Expect::None;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[start..i]);
            }
            // 行注释 //
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                let end = scan_line_end(bytes, i + 2);
                push_span_suffix(&mut out, "comment line double-slash", scope, &code[i..end]);
                i = end;
            }
            // 块注释 /* ... */
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                let end = scan_block_comment(bytes, i, spec.nested_block_comments);
                push_span_suffix(&mut out, "comment block", scope, &code[i..end]);
                i = end;
            }
            // Rust 原始字符串 r#"..."# / r"..."
            b'r' if spec.kind == LangKind::Rust
                && i + 1 < bytes.len()
                && matches!(bytes[i + 1], b'"' | b'#') =>
            {
                let mut hashes = 0usize;
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    j += 1;
                    while j < bytes.len() {
                        if bytes[j] == b'"' {
                            let mut h = 0usize;
                            while h < hashes && j + 1 + h < bytes.len() && bytes[j + 1 + h] == b'#'
                            {
                                h += 1;
                            }
                            if h == hashes {
                                j += 1 + hashes;
                                break;
                            }
                        }
                        j += 1;
                    }
                    push_span_suffix(&mut out, "string quoted double", scope, &code[i..j]);
                    i = j;
                    expect = Expect::None;
                } else {
                    let end = scan_ident(bytes, i);
                    push_escaped(&mut out, &code[i..end]);
                    i = end;
                    expect = Expect::None;
                }
            }
            // Rust 字节串 b"..." / b'x'
            b'b' if spec.kind == LangKind::Rust
                && i + 1 < bytes.len()
                && matches!(bytes[i + 1], b'"' | b'\'') =>
            {
                let quote = bytes[i + 1];
                let end = scan_quoted(bytes, i + 1, quote, quote == b'"');
                push_span_suffix(&mut out, "string quoted double", scope, &code[i..end]);
                i = end;
                expect = Expect::None;
            }
            // 双引号字符串
            b'"' => {
                let end = scan_quoted(bytes, i, b'"', spec.kind == LangKind::Rust);
                push_span_suffix(&mut out, "string quoted double", scope, &code[i..end]);
                i = end;
                expect = Expect::None;
            }
            // 反引号字符串（JS/TS/Go）
            b'`' if spec.backtick_strings => {
                let end = scan_quoted(bytes, i, b'`', true);
                push_span_suffix(&mut out, "string template", scope, &code[i..end]);
                i = end;
                expect = Expect::None;
            }
            // 单引号：JS/TS/Go/Zig/C/Kotlin 字符串或字符；Rust 生命周期 vs 字符字面量
            b'\'' => {
                if spec.single_quote_strings {
                    let end = scan_quoted(bytes, i, b'\'', false);
                    push_span_suffix(&mut out, "string quoted single", scope, &code[i..end]);
                    i = end;
                } else if spec.kind == LangKind::Rust {
                    // `'a'` 或 `'\n'` 为字符字面量，`'a` 为生命周期
                    let is_char = if i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i + 3 < bytes.len() && bytes[i + 3] == b'\''
                            || i + 2 < bytes.len()
                                && bytes[i + 2..].iter().take(8).any(|&c| c == b'\'')
                    } else {
                        // UTF-8 单字符后紧跟 `'`
                        code[i + 1..]
                            .chars()
                            .next()
                            .is_some_and(|ch| bytes.get(i + 1 + ch.len_utf8()) == Some(&b'\''))
                    };
                    if is_char {
                        let end = scan_quoted(bytes, i, b'\'', false);
                        push_span_suffix(&mut out, "string quoted single", scope, &code[i..end]);
                        i = end;
                    } else {
                        let end = scan_ident(bytes, i + 1);
                        push_span_suffix(
                            &mut out,
                            "storage modifier lifetime",
                            scope,
                            &code[i..end],
                        );
                        i = end;
                    }
                } else {
                    out.push('\'');
                    i += 1;
                }
                expect = Expect::None;
            }
            // `@attr`（WGSL / Zig 内建 / Kotlin / Swift）
            b'@' => {
                let end = scan_ident(bytes, i + 1);
                let class = match spec.kind {
                    LangKind::Wgsl => "entity name attribute",
                    LangKind::Zig => "support function builtin",
                    _ => "variable annotation",
                };
                push_span_suffix(&mut out, class, scope, &code[i..end]);
                i = end;
                expect = Expect::None;
            }
            // Rust 属性 `#[...]` / C 预处理器 `#include`
            b'#' => {
                if matches!(spec.kind, LangKind::C | LangKind::Cpp) {
                    let end = scan_ident(bytes, i + 1);
                    push_span_suffix(&mut out, "keyword control import", scope, &code[i..end]);
                    i = end;
                } else if spec.kind == LangKind::Rust
                    && (bytes.get(i + 1) == Some(&b'[')
                        || (bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[')))
                {
                    let start = i;
                    let mut depth = 0usize;
                    while i < bytes.len() {
                        if bytes[i] == b'[' {
                            depth += 1;
                        } else if bytes[i] == b']' {
                            depth -= 1;
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        i += 1;
                    }
                    push_span_suffix(&mut out, "variable annotation", scope, &code[start..i]);
                } else {
                    push_span_suffix(&mut out, "punctuation", scope, "#");
                    i += 1;
                }
                expect = Expect::None;
            }
            // 数字字面量
            b'0'..=b'9' => {
                let (end, is_float) = scan_number(bytes, i);
                let class = match (spec.kind, is_float) {
                    (LangKind::Rust, false) => "constant numeric integer decimal",
                    (LangKind::Rust, true) => "constant numeric float",
                    (LangKind::Wgsl, false) => "constant numeric decimal",
                    (LangKind::Wgsl, true) => "constant numeric float",
                    (_, true) => "constant numeric float",
                    (_, false) => "constant numeric",
                };
                push_span_suffix(&mut out, class, scope, &code[i..end]);
                i = end;
                expect = Expect::None;
            }
            // JSX/TSX 标签
            b'<' if spec.jsx => {
                if let Some(next) = try_scan_jsx_tag(code, i, scope, &mut out) {
                    i = next;
                    expect = Expect::None;
                } else {
                    push_span_suffix(&mut out, "keyword operator", scope, "<");
                    i += 1;
                    expect = Expect::None;
                }
            }
            // 标识符与关键字
            b if is_ident_start(b) => {
                let end = scan_ident(bytes, i);
                let word = &code[i..end];
                let next_ns = skip_spaces(bytes, end);
                let followed_by_paren = bytes.get(next_ns) == Some(&b'(');
                let followed_by_bang = spec.kind == LangKind::Rust && bytes.get(end) == Some(&b'!');

                let prev_expect = expect;
                expect = Expect::None;

                if prev_expect == Expect::FnName || prev_expect == Expect::GoFnOrReceiver {
                    push_span_suffix(&mut out, "entity name function", scope, word);
                } else if prev_expect == Expect::TypeName {
                    push_span_suffix(&mut out, "entity name type", scope, word);
                } else if prev_expect == Expect::AfterConsoleDot
                    && word == "log"
                    && spec.kind == LangKind::Js
                {
                    push_span_suffix(&mut out, "support function console", scope, word);
                } else if !spec.fn_kw.is_empty() && word == spec.fn_kw {
                    let cls = match spec.kind {
                        LangKind::Rust => "storage type function",
                        LangKind::Wgsl => "keyword other fn",
                        _ => "keyword declaration function",
                    };
                    push_span_suffix(&mut out, cls, scope, word);
                    expect = if spec.kind == LangKind::Go {
                        Expect::GoFnOrReceiver
                    } else {
                        Expect::FnName
                    };
                } else if spec.type_decl_kws.contains(&word) {
                    let cls = if spec.kind == LangKind::Wgsl && word == "struct" {
                        "keyword declaration struct"
                    } else {
                        "keyword declaration"
                    };
                    push_span_suffix(&mut out, cls, scope, word);
                    expect = Expect::TypeName;
                } else if spec.control_kws.contains(&word) {
                    push_span_suffix(&mut out, "keyword control", scope, word);
                } else if spec.storage_kws.contains(&word) {
                    push_span_suffix(&mut out, "storage type", scope, word);
                } else if spec.constants.contains(&word) {
                    push_span_suffix(&mut out, "constant language boolean", scope, word);
                } else if spec.primitive_types.contains(&word) {
                    let cls = match spec.kind {
                        LangKind::Rust => "storage type primitive",
                        LangKind::Wgsl => "storage type",
                        _ => "support type",
                    };
                    push_span_suffix(&mut out, cls, scope, word);
                } else if spec.kind == LangKind::Js
                    && word == "console"
                    && bytes.get(end) == Some(&b'.')
                {
                    push_span_suffix(&mut out, "support type object console", scope, word);
                    expect = Expect::AfterConsoleDot;
                } else if followed_by_bang {
                    push_span_suffix(&mut out, "support macro", scope, &code[i..end + 1]);
                    i = end + 1;
                    continue;
                } else if matches!(
                    spec.kind,
                    LangKind::Js | LangKind::Ts | LangKind::Jsx | LangKind::Tsx
                ) && prev_expect != Expect::AfterDot
                    && (looks_like_arrow_fn_assign(bytes, end) || looks_like_method_def(bytes, end))
                {
                    push_span_suffix(&mut out, "entity name function", scope, word);
                } else if followed_by_paren {
                    push_span_suffix(&mut out, "variable function", scope, word);
                } else if word.as_bytes()[0].is_ascii_uppercase()
                    && word.as_bytes().iter().any(|c| c.is_ascii_lowercase())
                {
                    push_span_suffix(&mut out, "entity name type", scope, word);
                } else if spec.kind == LangKind::Wgsl {
                    push_span_suffix(&mut out, "variable other", scope, word);
                } else {
                    push_escaped(&mut out, word);
                }
                i = end;
            }
            // Go 方法接收者 `func (r *T) Name(`
            b'(' if expect == Expect::GoFnOrReceiver => {
                let start = i;
                let mut depth = 1usize;
                i += 1;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'(' {
                        depth += 1;
                    } else if bytes[i] == b')' {
                        depth -= 1;
                    }
                    i += 1;
                }
                push_escaped(&mut out, &code[start..i]);
                expect = Expect::FnName;
            }
            b'.' => {
                push_span_suffix(&mut out, "punctuation", scope, ".");
                i += 1;
                if expect != Expect::AfterConsoleDot {
                    expect = Expect::AfterDot;
                }
            }
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b';' | b',' | b':' => {
                let start = i;
                i += 1;
                push_span_suffix(&mut out, "punctuation", scope, &code[start..i]);
                expect = Expect::None;
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^'
            | b'~' | b'?' => {
                let start = i;
                i += 1;
                while i < bytes.len()
                    && matches!(
                        bytes[i],
                        b'=' | b'>' | b'<' | b'&' | b'|' | b':' | b'+' | b'-'
                    )
                    && i - start < 3
                {
                    i += 1;
                }
                push_span_suffix(&mut out, "keyword operator", scope, &code[start..i]);
                expect = Expect::None;
            }
            _ => {
                let start = i;
                i += 1;
                while i < bytes.len() && !bytes[i].is_ascii() {
                    i += 1;
                }
                push_escaped(&mut out, &code[start..i]);
                expect = Expect::None;
            }
        }
    }

    out.push_str("</span>");
    out
}

// =========================================================================
// Python
// =========================================================================

const PY_CONTROL: &[&str] = &[
    "if", "elif", "else", "for", "while", "break", "continue", "return", "yield", "try", "except",
    "finally", "raise", "with", "as", "pass", "import", "from", "assert", "del", "global",
    "nonlocal", "lambda", "async", "await", "match", "case",
];

const PY_WORD_OPS: &[&str] = &["and", "or", "not", "in", "is"];

const PY_BUILTINS: &[&str] = &[
    "print",
    "len",
    "range",
    "int",
    "str",
    "float",
    "list",
    "dict",
    "set",
    "tuple",
    "bool",
    "bytes",
    "enumerate",
    "zip",
    "map",
    "filter",
    "sum",
    "min",
    "max",
    "abs",
    "round",
    "sorted",
    "reversed",
    "open",
    "type",
    "isinstance",
    "issubclass",
    "super",
    "hasattr",
    "getattr",
    "setattr",
    "any",
    "all",
    "id",
    "hash",
    "repr",
    "format",
    "input",
    "next",
    "iter",
];

const PY_CONSTANTS: &[&str] = &["True", "False", "None"];

fn highlight_python(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source python\">");
    let mut expect_fn = false;
    let mut expect_cls = false;
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let s = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[s..i]);
            }
            b'#' => {
                let end = scan_line_end(bytes, i + 1);
                push_span(&mut out, "comment line number-sign python", &code[i..end]);
                i = end;
            }
            b'@' => {
                let end = scan_ident(bytes, i + 1);
                push_span(&mut out, "variable annotation python", &code[i..end]);
                i = end;
            }
            b'"' | b'\'' => {
                let q = bytes[i];
                let end = if i + 2 < bytes.len() && bytes[i + 1] == q && bytes[i + 2] == q {
                    let mut j = i + 3;
                    while j + 2 < bytes.len() {
                        if bytes[j] == b'\\' {
                            j += 2;
                            continue;
                        }
                        if bytes[j] == q && bytes[j + 1] == q && bytes[j + 2] == q {
                            j += 3;
                            break;
                        }
                        j += 1;
                    }
                    j.min(bytes.len())
                } else {
                    scan_quoted(bytes, i, q, false)
                };
                push_span(&mut out, "string quoted python", &code[i..end]);
                i = end;
                expect_fn = false;
                expect_cls = false;
            }
            b'0'..=b'9' => {
                let (end, _) = scan_number(bytes, i);
                push_span(&mut out, "constant numeric python", &code[i..end]);
                i = end;
                expect_fn = false;
                expect_cls = false;
            }
            b if is_ident_start(b) => {
                // 字符串前缀 f"..." / r'...' / b"..."
                if matches!(b, b'f' | b'r' | b'b' | b'u' | b'F' | b'R' | b'B' | b'U')
                    && bytes.get(i + 1).is_some_and(|&c| c == b'"' || c == b'\'')
                {
                    let end = scan_quoted(bytes, i + 1, bytes[i + 1], false);
                    push_span(&mut out, "string quoted python", &code[i..end]);
                    i = end;
                    expect_fn = false;
                    expect_cls = false;
                    continue;
                }
                let end = scan_ident(bytes, i);
                let word = &code[i..end];
                if expect_fn {
                    push_span(&mut out, "entity name function python", word);
                    expect_fn = false;
                } else if expect_cls {
                    push_span(&mut out, "entity name class python", word);
                    expect_cls = false;
                } else if word == "def" {
                    push_span(&mut out, "storage type function python", word);
                    expect_fn = true;
                } else if word == "class" {
                    push_span(&mut out, "storage type class python", word);
                    expect_cls = true;
                } else if PY_CONTROL.contains(&word) {
                    push_span(&mut out, "keyword control python", word);
                } else if PY_WORD_OPS.contains(&word) {
                    push_span(&mut out, "keyword operator word python", word);
                } else if PY_CONSTANTS.contains(&word) {
                    push_span(&mut out, "constant language python", word);
                } else if PY_BUILTINS.contains(&word) {
                    push_span(&mut out, "support function builtin python", word);
                } else if bytes.get(skip_spaces(bytes, end)) == Some(&b'(') {
                    push_span(&mut out, "variable function python", word);
                } else if word == "self" {
                    push_span(&mut out, "variable language python", word);
                } else {
                    push_escaped(&mut out, word);
                }
                i = end;
            }
            b'(' | b')' | b'[' | b']' | b'{' | b'}' | b':' | b',' | b'.' => {
                let s = i;
                i += 1;
                push_span(&mut out, "punctuation python", &code[s..i]);
                expect_fn = false;
                expect_cls = false;
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^'
            | b'~' => {
                let s = i;
                i += 1;
                while i < bytes.len()
                    && matches!(bytes[i], b'=' | b'*' | b'/' | b'>' | b'<')
                    && i - s < 2
                {
                    i += 1;
                }
                push_span(&mut out, "keyword operator python", &code[s..i]);
                expect_fn = false;
                expect_cls = false;
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(&mut out, &code[s..i]);
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// TOML
// =========================================================================

fn highlight_toml(code: &str) -> String {
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source toml\">");
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        highlight_toml_line(line, &mut out);
    }
    out.push_str("</span>");
    out
}

fn highlight_toml_line(line: &str, out: &mut String) {
    let bytes = line.as_bytes();
    let indent = skip_spaces(bytes, 0);
    out.push_str(&line[..indent]);
    if indent >= bytes.len() {
        return;
    }
    if bytes[indent] == b'#' {
        push_span(out, "comment line number-sign toml", &line[indent..]);
        return;
    }
    if bytes[indent] == b'[' {
        let mut end = indent;
        while end < bytes.len() && bytes[end] != b'#' {
            end += 1;
        }
        let header = line[indent..end].trim_end();
        push_span(out, "entity name section toml", header);
        out.push_str(&line[indent + header.len()..end]);
        if end < bytes.len() {
            push_span(out, "comment line number-sign toml", &line[end..]);
        }
        return;
    }
    // 键值对或内联表
    let mut i = indent;
    let mut seen_eq = false;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' => {
                let s = i;
                while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                    i += 1;
                }
                out.push_str(&line[s..i]);
            }
            b'#' => {
                push_span(out, "comment line number-sign toml", &line[i..]);
                return;
            }
            b'"' => {
                let end = scan_quoted(bytes, i, b'"', false);
                push_span(out, "string quoted double toml", &line[i..end]);
                i = end;
            }
            b'\'' => {
                let end = scan_quoted(bytes, i, b'\'', false);
                push_span(out, "string quoted single toml", &line[i..end]);
                i = end;
            }
            b'=' => {
                push_span(out, "punctuation toml", "=");
                seen_eq = true;
                i += 1;
            }
            b'{' | b'}' | b'[' | b']' | b',' | b'.' => {
                let s = i;
                i += 1;
                push_span(out, "punctuation toml", &line[s..i]);
            }
            b'0'..=b'9' if seen_eq => {
                let (end, _) = scan_number(bytes, i);
                push_span(out, "constant numeric toml", &line[i..end]);
                i = end;
            }
            b if is_ident_start(b) || b == b'-' => {
                let s = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-'))
                {
                    i += 1;
                }
                let tok = &line[s..i];
                let next = skip_spaces(bytes, i);
                if !seen_eq || bytes.get(next) == Some(&b'=') {
                    push_span(out, "string unquoted toml", tok);
                } else if tok == "true" || tok == "false" {
                    push_span(out, "constant language boolean toml", tok);
                } else {
                    push_escaped(out, tok);
                }
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(out, &line[s..i]);
            }
        }
    }
}

// =========================================================================
// YAML
// =========================================================================

fn highlight_yaml(code: &str) -> String {
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source yaml\">");
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let bytes = line.as_bytes();
        let mut i = skip_spaces(bytes, 0);
        out.push_str(&line[..i]);
        if i >= bytes.len() {
            continue;
        }
        if bytes[i] == b'#' {
            push_span(&mut out, "comment line number-sign yaml", &line[i..]);
            continue;
        }
        if bytes[i] == b'-' && bytes.get(i + 1).is_none_or(|&b| b == b' ') {
            push_span(&mut out, "punctuation yaml", "-");
            i += 1;
            let sp = skip_spaces(bytes, i);
            out.push_str(&line[i..sp]);
            i = sp;
        }
        // 检查行首 `key:`
        if let Some(colon) = line[i..].find(':') {
            let key = &line[i..i + colon];
            let after = i + colon + 1;
            let valid_key = !key.is_empty()
                && !key.starts_with(['"', '\'', '#'])
                && bytes.get(after).is_none_or(|&b| b == b' ' || b == b'\t');
            if valid_key {
                out.push_str("<span class=\"meta mapping key yaml\">");
                push_span(&mut out, "string unquoted yaml", key);
                out.push_str("</span>");
                push_span(&mut out, "punctuation yaml", ":");
                i = after;
            }
        }
        // 高亮剩余值部分
        while i < bytes.len() {
            match bytes[i] {
                b' ' | b'\t' => {
                    let s = i;
                    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                        i += 1;
                    }
                    out.push_str(&line[s..i]);
                }
                b'#' => {
                    push_span(&mut out, "comment line number-sign yaml", &line[i..]);
                    break;
                }
                b'"' | b'\'' => {
                    let end = scan_quoted(bytes, i, bytes[i], false);
                    push_span(&mut out, "string quoted yaml", &line[i..end]);
                    i = end;
                }
                b'0'..=b'9' => {
                    let (end, _) = scan_number(bytes, i);
                    push_span(&mut out, "constant numeric yaml", &line[i..end]);
                    i = end;
                }
                _ => {
                    let s = i;
                    while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'#') {
                        i += 1;
                    }
                    let tok = &line[s..i];
                    if matches!(tok, "true" | "false" | "null" | "~") {
                        push_span(&mut out, "constant language yaml", tok);
                    } else {
                        push_span(&mut out, "string unquoted yaml", tok);
                    }
                }
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// Shell / Bash
// =========================================================================

const SH_KWS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case",
    "esac", "function", "select", "time", "coproc",
];

const SH_BUILTINS: &[&str] = &[
    "echo", "printf", "cd", "pwd", "export", "local", "readonly", "declare", "unset", "set",
    "return", "exit", "source", "eval", "exec", "read", "test", "true", "false", "shift",
];

fn highlight_shell(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source shell\">");
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let s = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[s..i]);
            }
            b'#' => {
                let end = scan_line_end(bytes, i + 1);
                push_span(&mut out, "comment line number-sign shell", &code[i..end]);
                i = end;
            }
            b'"' | b'\'' => {
                let end = scan_quoted(bytes, i, bytes[i], true);
                push_span(&mut out, "string quoted shell", &code[i..end]);
                i = end;
            }
            b'$' => {
                let s = i;
                i += 1;
                if bytes.get(i) == Some(&b'{') {
                    while i < bytes.len() && bytes[i] != b'}' {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                } else {
                    i = scan_ident(bytes, i);
                }
                push_span(&mut out, "variable other shell", &code[s..i]);
            }
            b'|' | b'&' | b';' | b'>' | b'<' => {
                let s = i;
                i += 1;
                if bytes.get(i).is_some_and(|&c| c == bytes[s]) {
                    i += 1;
                }
                push_span(&mut out, "keyword operator shell", &code[s..i]);
            }
            b if is_ident_start(b) => {
                let end = scan_ident(bytes, i);
                let tok = &code[i..end];
                if SH_KWS.contains(&tok) {
                    push_span(&mut out, "keyword control shell", tok);
                } else if SH_BUILTINS.contains(&tok) {
                    push_span(&mut out, "support function builtin shell", tok);
                } else {
                    push_escaped(&mut out, tok);
                }
                i = end;
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(&mut out, &code[s..i]);
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// SQL
// =========================================================================

fn is_sql_keyword(upper: &str) -> bool {
    matches!(
        upper,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "JOIN"
            | "LEFT"
            | "RIGHT"
            | "INNER"
            | "OUTER"
            | "FULL"
            | "CROSS"
            | "LATERAL"
            | "ON"
            | "AS"
            | "AND"
            | "OR"
            | "NOT"
            | "IN"
            | "IS"
            | "NULL"
            | "ORDER"
            | "BY"
            | "GROUP"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "INSERT"
            | "INTO"
            | "VALUES"
            | "UPDATE"
            | "SET"
            | "DELETE"
            | "CREATE"
            | "ALTER"
            | "DROP"
            | "TABLE"
            | "INDEX"
            | "USING"
            | "WITH"
            | "RECURSIVE"
            | "MATERIALIZED"
            | "UNION"
            | "ALL"
            | "CASE"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "DISTINCT"
            | "EXISTS"
            | "RETURNING"
            | "DESC"
            | "ASC"
            | "NULLS"
            | "LAST"
            | "FIRST"
            | "PRIMARY"
            | "KEY"
            | "REFERENCES"
            | "FOREIGN"
            | "DEFAULT"
            | "CHECK"
            | "UNIQUE"
            | "CONSTRAINT"
            | "CONFLICT"
            | "DO"
            | "NOTHING"
            | "BEGIN"
            | "COMMIT"
            | "ROLLBACK"
            | "ILIKE"
            | "LIKE"
            | "ESCAPE"
            | "FILTER"
            | "OVER"
            | "PARTITION"
            | "ANY"
            | "FOR"
            | "SHARE"
            | "IF"
            | "CASCADE"
            | "RESTRICT"
            | "GENERATED"
            | "ALWAYS"
            | "STORED"
            | "EXPLAIN"
            | "ANALYZE"
            | "VACUUM"
    )
}

fn is_sql_type(upper: &str) -> bool {
    matches!(
        upper,
        "INT"
            | "INTEGER"
            | "BIGINT"
            | "SMALLINT"
            | "SERIAL"
            | "BIGSERIAL"
            | "TEXT"
            | "VARCHAR"
            | "CHAR"
            | "BOOLEAN"
            | "BOOL"
            | "TIMESTAMPTZ"
            | "TIMESTAMP"
            | "DATE"
            | "UUID"
            | "BYTEA"
            | "JSON"
            | "JSONB"
            | "NUMERIC"
            | "FLOAT"
            | "REAL"
    )
}

fn highlight_sql(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source sql\">");
    let mut i = 0;
    let mut up_buf = [0u8; 24];
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let s = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[s..i]);
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                let end = scan_line_end(bytes, i + 2);
                push_span(&mut out, "comment line double-dash sql", &code[i..end]);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = scan_block_comment(bytes, i, false);
                push_span(&mut out, "comment block sql", &code[i..end]);
                i = end;
            }
            b'\'' => {
                let mut j = i + 1;
                while j < bytes.len() {
                    if bytes[j] == b'\'' {
                        if bytes.get(j + 1) == Some(&b'\'') {
                            j += 2;
                            continue;
                        }
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                push_span(&mut out, "string quoted single sql", &code[i..j]);
                i = j;
            }
            b'0'..=b'9' => {
                let (end, _) = scan_number(bytes, i);
                push_span(&mut out, "constant numeric sql", &code[i..end]);
                i = end;
            }
            b if is_ident_start(b) => {
                let end = scan_ident(bytes, i);
                let tok = &code[i..end];
                if tok.len() <= up_buf.len() && tok.is_ascii() {
                    for (d, s) in up_buf.iter_mut().zip(tok.bytes()) {
                        *d = s.to_ascii_uppercase();
                    }
                    let up = std::str::from_utf8(&up_buf[..tok.len()]).unwrap_or("");
                    if matches!(up, "TRUE" | "FALSE") {
                        push_span(&mut out, "constant language boolean sql", tok);
                    } else if is_sql_keyword(up) {
                        push_span(&mut out, "keyword other dml sql", tok);
                    } else if is_sql_type(up) {
                        push_span(&mut out, "storage type sql", tok);
                    } else if bytes.get(skip_spaces(bytes, end)) == Some(&b'(') {
                        push_span(&mut out, "support function sql", tok);
                    } else {
                        push_escaped(&mut out, tok);
                    }
                } else {
                    push_escaped(&mut out, tok);
                }
                i = end;
            }
            b'(' | b')' | b',' | b';' | b'.' => {
                let s = i;
                i += 1;
                push_span(&mut out, "punctuation sql", &code[s..i]);
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(&mut out, &code[s..i]);
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// CSS
// =========================================================================

fn highlight_css(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    out.push_str("<span class=\"source css\">");
    let mut brace_depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                let s = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push_str(&code[s..i]);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = scan_block_comment(bytes, i, false);
                push_span(&mut out, "comment block css", &code[i..end]);
                i = end;
            }
            b'"' | b'\'' => {
                let end = scan_quoted(bytes, i, bytes[i], false);
                push_span(&mut out, "string quoted css", &code[i..end]);
                i = end;
            }
            b'{' => {
                brace_depth += 1;
                push_span(&mut out, "punctuation css", "{");
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                push_span(&mut out, "punctuation css", "}");
                i += 1;
            }
            b'@' => {
                let mut end = i + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-')
                {
                    end += 1;
                }
                push_span(&mut out, "keyword control at-rule css", &code[i..end]);
                i = end;
            }
            b'#' if brace_depth > 0 => {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                push_span(&mut out, "constant other color css", &code[i..end]);
                i = end;
            }
            b'0'..=b'9' => {
                let (mut end, _) = scan_number(bytes, i);
                if bytes.get(end) == Some(&b'%') {
                    end += 1;
                }
                push_span(&mut out, "constant numeric css", &code[i..end]);
                i = end;
            }
            b if b.is_ascii_alphabetic() || b == b'-' || b == b'_' => {
                let s = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_'))
                {
                    i += 1;
                }
                let tok = &code[s..i];
                if brace_depth > 0 && bytes.get(skip_spaces(bytes, i)) == Some(&b':') {
                    push_span(&mut out, "support type property-name css", tok);
                } else if brace_depth == 0 {
                    push_span(&mut out, "entity name tag css", tok);
                } else {
                    push_span(&mut out, "support constant property-value css", tok);
                }
            }
            b':' | b';' | b',' | b'(' | b')' => {
                let s = i;
                i += 1;
                push_span(&mut out, "punctuation css", &code[s..i]);
            }
            _ => {
                let s = i;
                i += 1;
                push_escaped(&mut out, &code[s..i]);
            }
        }
    }
    out.push_str("</span>");
    out
}

// =========================================================================
// HTML & Vue SFC（含嵌入式 <script> / <style> 分派）
// =========================================================================

fn highlight_html(code: &str, root_class: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() * 3 + 64);
    let _ = write!(out, "<span class=\"{root_class}\">");
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            let end = code[i + 4..]
                .find("-->")
                .map_or(bytes.len(), |pos| i + 4 + pos + 3);
            push_span(&mut out, "comment block html", &code[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'<' && i + 1 < bytes.len() {
            let mut j = i + 1;
            let is_close = if bytes[j] == b'/' {
                j += 1;
                true
            } else {
                false
            };
            if j < bytes.len() && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'!') {
                let tag_start = j;
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'-' | b':' | b'_'))
                {
                    j += 1;
                }
                let tag_name = &code[tag_start..j];
                push_span(
                    &mut out,
                    "punctuation definition tag html",
                    if is_close { "</" } else { "<" },
                );
                push_span(&mut out, "entity name tag html", tag_name);

                // 解析属性直到 `>`
                let attr_region_start = j;
                while j < bytes.len() && bytes[j] != b'>' {
                    match bytes[j] {
                        b' ' | b'\t' | b'\n' | b'\r' => {
                            let s = j;
                            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                                j += 1;
                            }
                            out.push_str(&code[s..j]);
                        }
                        b'/' if bytes.get(j + 1) == Some(&b'>') => {
                            push_span(&mut out, "punctuation definition tag html", "/");
                            j += 1;
                        }
                        b'"' | b'\'' => {
                            let end = scan_quoted(bytes, j, bytes[j], true);
                            push_span(&mut out, "string quoted double html", &code[j..end]);
                            j = end;
                        }
                        b'=' => {
                            push_span(&mut out, "punctuation html", "=");
                            j += 1;
                        }
                        b if b.is_ascii_alphabetic() || matches!(b, b'@' | b':' | b'v' | b'_') => {
                            let s = j;
                            while j < bytes.len()
                                && !matches!(
                                    bytes[j],
                                    b' ' | b'\t' | b'\n' | b'\r' | b'=' | b'>' | b'/'
                                )
                            {
                                j += 1;
                            }
                            push_span(&mut out, "entity other attribute-name html", &code[s..j]);
                        }
                        _ => {
                            let s = j;
                            j += 1;
                            push_escaped(&mut out, &code[s..j]);
                        }
                    }
                }
                let attrs_raw = &code[attr_region_start..j];
                if j < bytes.len() && bytes[j] == b'>' {
                    push_span(&mut out, "punctuation definition tag html", ">");
                    j += 1;
                }
                i = j;

                // `<script>...</script>` 与 `<style>...</style>` 内部代码交由对应语言高亮
                if !is_close && tag_name.eq_ignore_ascii_case("script") {
                    if let Some(rel_end) = find_closing_tag_ci(&code[i..], "</script>") {
                        let body = &code[i..i + rel_end];
                        let is_ts = attrs_raw.contains("lang=\"ts\"")
                            || attrs_raw.contains("lang='ts'")
                            || attrs_raw.contains("lang=\"typescript\"");
                        let spec = if is_ts { &TS_SPEC } else { &JS_SPEC };
                        out.push_str(&highlight_clike(body, spec));
                        i += rel_end;
                    }
                } else if !is_close && tag_name.eq_ignore_ascii_case("style") {
                    if let Some(rel_end) = find_closing_tag_ci(&code[i..], "</style>") {
                        let body = &code[i..i + rel_end];
                        out.push_str(&highlight_css(body));
                        i += rel_end;
                    }
                }
                continue;
            }
        }
        let s = i;
        i += 1;
        while i < bytes.len() && bytes[i] != b'<' {
            i += 1;
        }
        push_escaped(&mut out, &code[s..i]);
    }
    out.push_str("</span>");
    out
}

fn find_closing_tag_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.len() > hb.len() {
        return None;
    }
    for i in 0..=hb.len() - nb.len() {
        if hb[i] == b'<' && hb[i + 1] == b'/' && hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
            return Some(i);
        }
    }
    None
}

// =========================================================================
// Diff
// =========================================================================

fn highlight_diff(code: &str) -> String {
    let mut out = String::with_capacity(code.len() * 2 + 64);
    out.push_str("<span class=\"source diff\">");
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if line.starts_with("@@") {
            push_span(&mut out, "meta diff range diff", line);
        } else if line.starts_with("+++") || line.starts_with("---") {
            push_span(&mut out, "meta diff header diff", line);
        } else if line.starts_with('+') {
            push_span(&mut out, "markup inserted diff", line);
        } else if line.starts_with('-') {
            push_span(&mut out, "markup deleted diff", line);
        } else {
            push_escaped(&mut out, line);
        }
    }
    out.push_str("</span>");
    out
}
