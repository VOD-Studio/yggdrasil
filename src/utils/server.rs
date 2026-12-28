//! 服务端共享工具。
//!
//! 集中跨模块重复的服务端常量与工具函数（issue #7 重复常量去重）。

use http::{header, HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};

/// 以弱比较判断请求的 If-None-Match 是否匹配已有响应的 ETag。
pub(crate) fn matches_if_none_match(request: &HeaderMap, etag: &HeaderValue) -> bool {
    let etag = etag.to_str().unwrap_or_default();
    let opaque = etag.strip_prefix("W/").unwrap_or(etag);
    request
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').any(|tag| {
                let tag = tag.trim();
                tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == opaque
            })
        })
}

/// 明文 token / 任意字符串 → SHA-256 hex。
///
/// 此前 `auth/session.rs` 与 `mcp/auth.rs` 各有一份逐字相同的实现。
pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// 邮箱格式正则（`^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$`）。
///
/// 此前 `api/auth.rs` 与 `api/comments/helpers.rs` 各有一份逐字相同的 LazyLock。
pub static EMAIL_REGEX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$")
        .expect("EMAIL_REGEX 正则模式应在编译期通过校验")
});

/// 上传文件大小上限（5 MiB）。
///
/// 此前 `api/upload.rs` 与 `mcp/tools/media.rs` 各定义一份相同的常量。
pub const MAX_FILE_SIZE: usize = 5 * 1024 * 1024;

const DEFAULT_MIGRATE_STARTUP_TIMEOUT_SECS: u64 = 30;
const MIN_MIGRATE_STARTUP_TIMEOUT_SECS: u64 = 1;
const MAX_MIGRATE_STARTUP_TIMEOUT_SECS: u64 = 3600;

fn parse_migrate_startup_timeout_value(raw: Option<&str>) -> u64 {
    raw.and_then(|s| s.trim().parse::<u64>().ok())
        .map(|secs| {
            secs.clamp(
                MIN_MIGRATE_STARTUP_TIMEOUT_SECS,
                MAX_MIGRATE_STARTUP_TIMEOUT_SECS,
            )
        })
        .unwrap_or(DEFAULT_MIGRATE_STARTUP_TIMEOUT_SECS)
}

/// 启动期数据库迁移超时窗口（秒），由 `MIGRATE_STARTUP_TIMEOUT_SECS` 控制，默认 30，
/// 钳位在 `[1, 3600]` 秒，避免极大值导致 `Instant + Duration` 溢出 panic。
///
/// 此前 `main.rs` 与 `db/pool.rs`（`get_conn_for_startup`、`ensure_database_exists` 两处）
/// 各有一份逐字相同的 `.ok().and_then(parse).unwrap_or(30)` 解析链。
pub fn parse_migrate_startup_timeout() -> u64 {
    let raw = std::env::var("MIGRATE_STARTUP_TIMEOUT_SECS").ok();
    parse_migrate_startup_timeout_value(raw.as_deref())
}

/// 默认匿名公开页 HTML 缓存时长（秒）。
pub const DEFAULT_SSR_CACHE_SECS: u64 = 60;

pub fn parse_bool_value(value: Option<&str>, default: bool) -> bool {
    match value.map(str::trim) {
        Some(value)
            if value.eq_ignore_ascii_case("1")
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("yes")
                || value.eq_ignore_ascii_case("on") =>
        {
            true
        }
        Some(value)
            if value.eq_ignore_ascii_case("0")
                || value.eq_ignore_ascii_case("false")
                || value.eq_ignore_ascii_case("no")
                || value.eq_ignore_ascii_case("off") =>
        {
            false
        }
        _ => default,
    }
}

/// Read a boolean environment variable with an explicit default.
pub fn parse_env_bool(name: &str, default: bool) -> bool {
    let value = std::env::var(name).ok();
    parse_bool_value(value.as_deref(), default)
}

/// SSR cache TTL from the environment, with the shared default.
pub fn parse_ssr_cache_secs() -> u64 {
    std::env::var("SSR_CACHE_SECS")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_SSR_CACHE_SECS)
}

/// 转义 SQL `LIKE` 模式串中的特殊字符（`\`、`%`、`_`），配合 `ESCAPE '\\'` 使用。
///
/// 此前 `api/posts/list.rs`（逐字符循环）与 `api/posts/search.rs`、`mcp/tools/read.rs`
///（replace 链）各有一份实现；统一为等价且更简洁的 replace 链风格。
pub fn escape_like_pattern(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
#[cfg(test)]
mod tests {
    use super::parse_bool_value;

    #[test]
    fn parse_bool_value_accepts_common_spellings() {
        for value in ["1", "true", "yes", "on"] {
            assert!(parse_bool_value(Some(value), false));
        }
        for value in ["0", "false", "no", "off"] {
            assert!(!parse_bool_value(Some(value), true));
        }
    }

    #[test]
    fn parse_migrate_startup_timeout_clamps_extremes() {
        use super::parse_migrate_startup_timeout_value;
        assert_eq!(parse_migrate_startup_timeout_value(None), 30);
        assert_eq!(parse_migrate_startup_timeout_value(Some("bad")), 30);
        assert_eq!(parse_migrate_startup_timeout_value(Some("0")), 1);
        assert_eq!(
            parse_migrate_startup_timeout_value(Some("18446744073709551615")),
            3600
        );
        assert_eq!(parse_migrate_startup_timeout_value(Some("90")), 90);
    }

    #[test]
    fn parse_bool_value_uses_default_for_unknown_values() {
        assert!(parse_bool_value(Some("maybe"), true));
        assert!(!parse_bool_value(Some("maybe"), false));
        assert!(parse_bool_value(None, true));
        assert!(!parse_bool_value(None, false));
    }
}
