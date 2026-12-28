//! 语言注册表与围栏代码块 info string 解析。
//!
//! 支持的语言通过 [`LANGUAGES`] 注册（镜像名、运行命令、默认资源限制、是否允许网络）。
//! [`parse_fence_info`] 解析 markdown 围栏代码块的信息串，识别 `runnable` 标记与
//! 可选的 JSON 资源覆盖（如 `python runnable {"timeout_secs":10}`）。
//!
//! 实际可用语言默认即注册表里的全部；若设置了 `CODE_RUNNER_LANGUAGES`
//! 环境变量，则进一步收窄到该白名单内（[`is_supported_lang`]）。
//!
//! **别名归一化**：[`normalize_lang`] 把 `js`/`javascript` 归一为 `node`、
//! `rs` 归一为 `rust`、`ts`/`typescript` 归一为 `bun`。归一化在 [`parse_fence_info`]
//! 与 [`is_supported_lang`] 内完成，markdown 渲染期就把别名换成 canonical key，
//! 下游 `data-lang` / `ExecRequest.language` / `LANGUAGES.get` 只见到 canonical
//! 名（`python`/`node`/`go`/`rust`/`bun`），不再出现别名，避免查表落空。

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::infra::docker::CacheVolume;
use crate::infra::runner_config::{ResourceLimits, RUNNER_CONFIG};

/// 单个语言的运行定义。语言名即 [`LANGUAGES`] 的 key，不再冗余存字段。
pub struct LanguageDef {
    /// 容器镜像（task 12 的 docker build 产出，如 `yggdrasil-runner-python:latest`）。
    pub image: String,
    /// 容器内执行命令（源码会注入到 `/code/main.{ext}`）。
    pub run_cmd: String,
    pub extension: String,
    pub default_limits: ResourceLimits,
    /// 该语言本身是否允许网络（与全局/请求级 allow_network 取与）。
    pub allow_network: bool,
    /// 跨运行持久化的编译缓存卷：docker.rs 把该 named volume 挂载到 mount_path，
    /// 使每次运行复用上次编译产物（仅编译型语言使用；解释型为 None）。
    pub cache_volume: Option<CacheVolume>,
}

/// 内置语言注册表。新增语言时在此 `insert` 即可默认启用；
/// 若运维需要收窄，设置 `CODE_RUNNER_LANGUAGES` 为逗号分隔列表。
pub static LANGUAGES: LazyLock<HashMap<String, LanguageDef>> = LazyLock::new(|| {
    let mut m = HashMap::new();

    m.insert(
        "python".to_string(),
        LanguageDef {
            image: "yggdrasil-runner-python:latest".to_string(),
            // -u (unbuffered)：强制 stdout/stderr 行刷新。
            // 容器 attach 用 pipe（非 TTY），Python 默认对 pipe 做块缓冲（4KB），
            // 导致流式输出失效——print 的内容攒在缓冲区，进程退出才一次性刷出。
            // -u 等价于 PYTHONUNBUFFERED=1，让每行 print 立即写出。
            run_cmd: "python -u /code/main.py".to_string(),
            extension: "py".to_string(),
            default_limits: ResourceLimits {
                cpu_cores: 1.0,
                memory_mb: 256,
                timeout_secs: 5,
                output_bytes: 1_048_576,
                allow_network: false,
            },
            allow_network: false,
            cache_volume: None, // 解释型，无编译缓存
        },
    );

    m.insert(
        "node".to_string(),
        LanguageDef {
            image: "yggdrasil-runner-node:latest".to_string(),
            run_cmd: "node /code/main.js".to_string(),
            extension: "js".to_string(),
            default_limits: ResourceLimits {
                cpu_cores: 1.0,
                memory_mb: 256,
                timeout_secs: 5,
                output_bytes: 1_048_576,
                allow_network: false,
            },
            allow_network: false,
            cache_volume: None, // 解释型，无编译缓存
        },
    );

    // 编译型语言：go run 是单条命令（内部编译 + 运行），使用容器私有 tmpfs
    // `/tmp/go-cache` 作为 GOCACHE，杜绝跨次运行的共享可写缓存卷投毒与磁盘耗尽。
    // Go ≥1.20 不分发预编译 stdlib，无跨次缓存时每次在容器内编译，timeout 保持 10s。
    m.insert(
        "go".to_string(),
        LanguageDef {
            image: "yggdrasil-runner-go:latest".to_string(),
            run_cmd: "env GOCACHE=/tmp/go-cache go run /code/main.go".to_string(),
            extension: "go".to_string(),
            default_limits: ResourceLimits {
                cpu_cores: 1.0,
                memory_mb: 256,
                timeout_secs: 10,
                output_bytes: 1_048_576,
                allow_network: false,
            },
            allow_network: false,
            cache_volume: None,
        },
    );

    // rustc 编译 + 运行是两步，但 docker.rs 注入脚本用 exec 执行 run_cmd，
    // exec 替换 shell 进程后 "A && B" 后半段不执行，故镜像内置 run-rust.sh wrapper。
    // rustc 内存开销大、编译慢，memory 提到 512MB、timeout 提到 15s。
    m.insert(
        "rust".to_string(),
        LanguageDef {
            image: "yggdrasil-runner-rust:latest".to_string(),
            run_cmd: "/usr/local/bin/run-rust.sh".to_string(),
            extension: "rs".to_string(),
            default_limits: ResourceLimits {
                cpu_cores: 1.0,
                memory_mb: 512,
                timeout_secs: 15,
                output_bytes: 1_048_576,
                allow_network: false,
            },
            allow_network: false,
            cache_volume: None, // std 预编译随工具链分发，冷编译仅 ~1s，无需缓存卷
        },
    );

    // bun：原生 TypeScript 运行器（无需 tsc 预编译）。`ts`/`typescript` 别名
    // 归一到 `bun`（见 LANG_ALIASES）。bun 镜像用官方安装脚本装在 alpine 上，
    // 单步 `bun run /code/main.ts` 直接执行，无需 wrapper。
    // 默认资源与 node 对齐：JS 运行时开销相近，256MB/5s 足够。
    m.insert(
        "bun".to_string(),
        LanguageDef {
            image: "yggdrasil-runner-bun:latest".to_string(),
            run_cmd: "bun run /code/main.ts".to_string(),
            extension: "ts".to_string(),
            default_limits: ResourceLimits {
                cpu_cores: 1.0,
                memory_mb: 256,
                timeout_secs: 5,
                output_bytes: 1_048_576,
                allow_network: false,
            },
            allow_network: false,
            cache_volume: None, // 解释型，无编译缓存
        },
    );

    m
});

/// 语言别名 → canonical key 映射。
///
/// canonical key（`python`/`node`/`go`/`rust`/`bun`）本身不在表里——它们原样
/// 通过。仅收录读者/作者习惯的简写：`js`/`javascript`→`node`、`rs`→`rust`、
/// `ts`/`typescript`→`bun`。比较大小写不敏感（见 [`normalize_lang`]）。
const LANG_ALIASES: &[(&str, &str)] = &[
    ("js", "node"),
    ("javascript", "node"),
    ("rs", "rust"),
    ("ts", "bun"),
    ("typescript", "bun"),
];

/// 把语言标识归一化为 `LANGUAGES` 注册表里的 canonical key。
///
/// 步骤：trim → lowercase → 查 [`LANG_ALIASES`]，命中返回映射值，未命中返回
/// trim+lowercase 后的原值（保证 canonical 名与未注册字符串都能被调用方处理）。
///
/// 归一化是 [`is_supported_lang`] / [`parse_fence_info`] 的前置步骤，也是
/// `execute.rs` 在 `LANGUAGES.get` 前必须调用的——否则用别名查表会落空。
pub fn normalize_lang(lang: &str) -> String {
    let clean = lang.trim().to_lowercase();
    for &(from, to) in LANG_ALIASES {
        if clean == from {
            return to.to_string();
        }
    }
    clean
}

/// 是否支持该语言：先 [`normalize_lang`] 归一化，再查 `LANGUAGES` 注册表。
/// 若设置了 `CODE_RUNNER_LANGUAGES`，还需同时在该白名单内（用于收窄可用语言，
/// 白名单用 canonical key 比较——运维写 `node` 而非 `js`）；未设置则全部放行。
pub fn is_supported_lang(lang: &str) -> bool {
    let canonical = normalize_lang(lang);
    LANGUAGES.contains_key(&canonical)
        && RUNNER_CONFIG
            .languages
            .as_ref()
            .is_none_or(|list| list.iter().any(|l| l == &canonical))
}

/// 解析部分覆盖 JSON，并以目标语言默认限制补齐未提供的字段。
fn parse_partial_limits(lang: &str, json: &str) -> Option<ResourceLimits> {
    #[derive(serde::Deserialize)]
    struct PartialLimits {
        cpu_cores: Option<f64>,
        memory_mb: Option<u64>,
        timeout_secs: Option<u64>,
        output_bytes: Option<u64>,
        allow_network: Option<bool>,
    }

    let partial: PartialLimits = serde_json::from_str(json).ok()?;
    let mut base = LANGUAGES
        .get(lang)
        .map(|def| def.default_limits.clone())
        .unwrap_or_default();
    if let Some(v) = partial.cpu_cores {
        base.cpu_cores = v;
    }
    if let Some(v) = partial.memory_mb {
        base.memory_mb = v;
    }
    if let Some(v) = partial.timeout_secs {
        base.timeout_secs = v;
    }
    if let Some(v) = partial.output_bytes {
        base.output_bytes = v;
    }
    if let Some(v) = partial.allow_network {
        base.allow_network = v;
    }
    Some(base)
}

/// 解析围栏代码块的 info string。
///
/// 格式：`<lang> [runnable|run] [ {<ResourceLimits JSON>} ]`
///
/// 返回 `(lang, runnable, overrides)`。`lang` 已经过 [`normalize_lang`] 归一化
/// （`js`→`node`、`ts`→`bun` 等），下游 markdown 渲染 / ExecRequest.language /
/// `LANGUAGES.get` 都拿到 canonical key。支持 JSON 内含空白及部分字段覆盖；
/// 未知 token 静默忽略；JSON 解析失败时 overrides 为 None。
pub fn parse_fence_info(info: &str) -> (String, bool, Option<ResourceLimits>) {
    let trimmed = info.trim();
    if trimmed.is_empty() {
        return (String::new(), false, None);
    }
    let (raw_lang, rest) = match trimmed.find(char::is_whitespace) {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim()),
        None => (trimmed, ""),
    };
    let lang = normalize_lang(raw_lang);
    let mut runnable = false;
    let mut overrides = None;

    let (before_json, json_and_after) = match rest.find('{') {
        Some(idx) => (&rest[..idx], Some(&rest[idx..])),
        None => (rest, None),
    };
    for tok in before_json.split_whitespace() {
        if tok == "runnable" || tok == "run" {
            runnable = true;
        }
    }
    if let Some(tail) = json_and_after {
        if let Some(end_rel) = tail.rfind('}') {
            let json_slice = &tail[..=end_rel];
            overrides = parse_partial_limits(&lang, json_slice);
            for tok in tail[end_rel + 1..].split_whitespace() {
                if tok == "runnable" || tok == "run" {
                    runnable = true;
                }
            }
        }
    }

    (lang, runnable, overrides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fence_info_runnable_marker() {
        let (lang, runnable, overrides) = parse_fence_info("python runnable");
        assert_eq!(lang, "python");
        assert!(runnable);
        assert!(overrides.is_none());
    }

    #[test]
    fn parse_fence_info_run_alias() {
        let (lang, runnable, _) = parse_fence_info("node run");
        assert_eq!(lang, "node");
        assert!(runnable);
    }

    #[test]
    fn parse_fence_info_with_overrides() {
        let (lang, runnable, overrides) = parse_fence_info(
            r#"node runnable {"timeout_secs":10,"memory_mb":512,"allow_network":true,"cpu_cores":1.0,"output_bytes":1024}"#,
        );
        assert_eq!(lang, "node");
        assert!(runnable);
        let limits = overrides.unwrap();
        assert_eq!(limits.timeout_secs, 10);
        assert_eq!(limits.memory_mb, 512);
        assert!(limits.allow_network);

        // 支持含空白的部分 JSON 覆盖，并保留目标语言的默认限制（如 rust 默认 512MB）。
        let (lang, runnable, partial) = parse_fence_info(r#"rust runnable { "timeout_secs": 20 }"#);
        assert_eq!(lang, "rust");
        assert!(runnable);
        let partial = partial.expect("带空格的部分 JSON 覆盖应解析成功");
        assert_eq!(partial.timeout_secs, 20);
        assert_eq!(partial.memory_mb, 512);
    }

    #[test]
    fn go_runner_does_not_mount_shared_writable_cache_volume() {
        let go = LANGUAGES.get("go").expect("go must be registered");
        assert!(go.cache_volume.is_none(), "Go 运行器不得挂载共享可写缓存卷");
        assert!(
            go.run_cmd.contains("GOCACHE=/tmp/go-cache"),
            "Go 运行器应使用容器私有 tmpfs 缓存: {}",
            go.run_cmd
        );
    }

    #[test]
    fn parse_fence_info_not_runnable() {
        let (lang, runnable, _) = parse_fence_info("rust");
        assert_eq!(lang, "rust");
        assert!(!runnable);
    }

    #[test]
    fn parse_fence_info_empty() {
        let (lang, runnable, overrides) = parse_fence_info("");
        assert_eq!(lang, "");
        assert!(!runnable);
        assert!(overrides.is_none());
    }

    #[test]
    fn parse_fence_info_case_insensitive_lang() {
        let (lang, _, _) = parse_fence_info("PYTHON runnable");
        assert_eq!(lang, "python");
    }

    #[test]
    fn parse_fence_info_malformed_json_yields_none() {
        let (lang, runnable, overrides) = parse_fence_info(r#"python runnable {not valid json}"#);
        assert_eq!(lang, "python");
        assert!(runnable);
        assert!(overrides.is_none(), "malformed JSON should yield None");
    }

    #[test]
    fn is_supported_lang_default_all_open() {
        // 默认未设 CODE_RUNNER_LANGUAGES：注册表里的语言全部放行。
        assert!(is_supported_lang("python"));
        assert!(is_supported_lang("node"));
        assert!(is_supported_lang("go"));
        assert!(is_supported_lang("rust"));
        // 未注册的语言仍不支持。
        assert!(!is_supported_lang("ruby"));
        assert!(!is_supported_lang(""));
    }

    #[test]
    fn is_supported_lang_case_and_whitespace_insensitive() {
        assert!(is_supported_lang(" Python "));
        assert!(is_supported_lang("NODE"));
    }

    // ---- 别名归一化（normalize_lang / parse_fence_info / is_supported_lang 三处协同）----

    #[test]
    fn normalize_lang_canonical_passthrough() {
        // canonical key 原样通过（仅 trim+lowercase）。
        assert_eq!(normalize_lang("python"), "python");
        assert_eq!(normalize_lang("node"), "node");
        assert_eq!(normalize_lang("go"), "go");
        assert_eq!(normalize_lang("rust"), "rust");
        assert_eq!(normalize_lang("bun"), "bun");
    }

    #[test]
    fn normalize_lang_aliases() {
        // 别名 → canonical。
        assert_eq!(normalize_lang("js"), "node");
        assert_eq!(normalize_lang("javascript"), "node");
        assert_eq!(normalize_lang("rs"), "rust");
        assert_eq!(normalize_lang("ts"), "bun");
        assert_eq!(normalize_lang("typescript"), "bun");
    }

    #[test]
    fn normalize_lang_case_and_whitespace_insensitive() {
        // 输入容忍：大小写、首尾空白。匹配 is_supported_lang 的既有契约。
        assert_eq!(normalize_lang("  JS  "), "node");
        assert_eq!(normalize_lang("JavaScript"), "node");
        assert_eq!(normalize_lang("\tRS\t"), "rust");
        assert_eq!(normalize_lang("TypeScript"), "bun");
    }

    #[test]
    fn normalize_lang_unregistered_passthrough() {
        // 未在别名表、未在注册表的语言原样返回（trim+lowercase 后），
        // 由调用方决定是否拒绝。normalize_lang 不做存在性判断。
        assert_eq!(normalize_lang("ruby"), "ruby");
        assert_eq!(normalize_lang("Brainfuck"), "brainfuck");
        assert_eq!(normalize_lang(""), "");
    }

    #[test]
    fn is_supported_lang_accepts_aliases() {
        // 别名经 normalize_lang 归一后命中注册表，应放行。
        assert!(is_supported_lang("js"));
        assert!(is_supported_lang("javascript"));
        assert!(is_supported_lang("rs"));
        assert!(is_supported_lang("ts"));
        assert!(is_supported_lang("typescript"));
    }

    #[test]
    fn is_supported_lang_accepts_bun_canonical() {
        // bun 作为新增 canonical key，默认放行。
        assert!(is_supported_lang("bun"));
    }

    #[test]
    fn parse_fence_info_normalizes_alias_to_canonical() {
        // 关键契约：parse_fence_info 返回的 lang 是 canonical key，
        // 下游 markdown.rs 的 data-lang / class="language-{lang}" 直接用此值。
        let (lang, runnable, _) = parse_fence_info("js runnable");
        assert_eq!(lang, "node");
        assert!(runnable);

        let (lang, _, _) = parse_fence_info("typescript runnable");
        assert_eq!(lang, "bun");

        let (lang, _, _) = parse_fence_info("rs runnable");
        assert_eq!(lang, "rust");

        // 大小写不敏感。
        let (lang, _, _) = parse_fence_info("JavaScript runnable");
        assert_eq!(lang, "node");
    }

    #[test]
    fn parse_fence_info_bun_canonical_runs_as_ts() {
        // bun 自身是 canonical，runnable 块以 bun 执行。
        let (lang, runnable, _) = parse_fence_info("bun runnable");
        assert_eq!(lang, "bun");
        assert!(runnable);
    }
}
