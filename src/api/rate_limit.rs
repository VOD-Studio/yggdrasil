//! 基于 governor 的多级限流（仅 `feature = "server"` 生效）。
//!
//! 支持按 `TRUSTED_PROXY_COUNT` 从 `X-Forwarded-For` / `X-Real-IP` 提取客户端 IP；
//! 未配置可信代理时 Axum handler 回退到 TCP 对端地址，server function 无对端地址时
//! 回退到 `"unknown"` 共享桶。生产环境应在反向代理后配置 `TRUSTED_PROXY_COUNT`。

#[cfg(feature = "server")]
use axum::http::StatusCode;
#[cfg(feature = "server")]
use axum::response::{IntoResponse, Response};
#[cfg(feature = "server")]
use governor::{clock::Clock, DefaultKeyedRateLimiter, Quota, RateLimiter};
#[cfg(feature = "server")]
use std::num::NonZeroU32;
#[cfg(feature = "server")]
use std::sync::LazyLock;
#[cfg(feature = "server")]
use std::sync::Once;
#[cfg(feature = "server")]
use std::time::Duration;

#[cfg(feature = "server")]
pub(crate) fn nz(val: u32) -> NonZeroU32 {
    // val.max(1) 保证 ≥ 1，NonZeroU32::new 必然 Some；expect 说明该不变量。
    NonZeroU32::new(val.max(1)).expect("val.max(1) 保证非零，NonZeroU32::new 不可能失败")
}

#[cfg(feature = "server")]
type IpLimiter = DefaultKeyedRateLimiter<String>;

#[cfg(feature = "server")]
fn per_sec_limiter(per_sec: u32, burst: u32) -> IpLimiter {
    RateLimiter::keyed(Quota::per_second(nz(per_sec)).allow_burst(nz(burst)))
}

/// governor 0.8 无 `Quota::per_day`，用 `with_period(24h)` + `allow_burst(daily)`
/// 模拟：每 24h 补充 1 token、突发上限即日额度，等效于「每日最多 daily 次」。
#[cfg(feature = "server")]
fn daily_limiter(daily: u32) -> IpLimiter {
    RateLimiter::keyed(
        Quota::with_period(Duration::from_secs(86_400))
            .expect("with_period 仅在 Duration 为 0 时返回 None；86_400s 必然 Some")
            .allow_burst(nz(daily)),
    )
}

/// 全部 IP 键控限流器集合：集中构造并向 GC 暴露统一遍历入口。
///
/// - `comment_upload` / `comment_upload_daily`：匿名评论传图双层桶，与 admin `upload` 隔离；
/// - `code_exec` / `code_exec_daily`：容器代码执行双层桶；
/// - `suggest`（10/30）、`mcp_preauth`（30/100）：固定额度，不随 settings 变化；
/// - `unknown_bucket`：无法识别真实 IP（`"unknown"`）时使用的宽松桶。
#[cfg(feature = "server")]
struct Limiters {
    strict: IpLimiter,
    upload: IpLimiter,
    image: IpLimiter,
    comment: IpLimiter,
    comment_upload: IpLimiter,
    comment_upload_daily: IpLimiter,
    code_exec: IpLimiter,
    code_exec_daily: IpLimiter,
    suggest: IpLimiter,
    mcp_preauth: IpLimiter,
    unknown_bucket: IpLimiter,
}

#[cfg(feature = "server")]
impl Limiters {
    fn from_config() -> Self {
        let c = crate::config::rate_limit();
        Self {
            strict: per_sec_limiter(c.strict_per_sec, c.strict_burst),
            upload: per_sec_limiter(c.upload_per_sec, c.upload_burst),
            image: per_sec_limiter(c.image_per_sec, c.image_burst),
            comment: per_sec_limiter(c.comment_per_sec, c.comment_burst),
            comment_upload: per_sec_limiter(c.comment_upload_per_sec, c.comment_upload_burst),
            comment_upload_daily: daily_limiter(c.comment_upload_daily),
            code_exec: per_sec_limiter(c.code_exec_per_sec, c.code_exec_burst),
            code_exec_daily: daily_limiter(c.code_exec_daily),
            suggest: per_sec_limiter(10, 30),
            mcp_preauth: per_sec_limiter(30, 100),
            unknown_bucket: per_sec_limiter(c.unknown_per_sec, c.unknown_burst),
        }
    }

    fn all(&self) -> [&IpLimiter; 11] {
        [
            &self.strict,
            &self.upload,
            &self.image,
            &self.comment,
            &self.comment_upload,
            &self.comment_upload_daily,
            &self.code_exec,
            &self.code_exec_daily,
            &self.suggest,
            &self.mcp_preauth,
            &self.unknown_bucket,
        ]
    }
}

#[cfg(feature = "server")]
static LIMITERS: LazyLock<Limiters> = LazyLock::new(Limiters::from_config);

/// 限流桶 GC 间隔（默认 300s，由 `ratelimit_gc_interval_secs` 控制）；定期回收已冷却的 IP 键防内存膨胀。
#[cfg(feature = "server")]
fn limiter_gc_interval() -> Duration {
    let secs = crate::config::rate_limit().gc_interval_secs;
    Duration::from_secs(u64::from(secs.max(1)))
}

/// 惰性启动后台限流桶 GC 任务（全进程仅一次），定期对全部限流器调用 `retain_recent`。
#[cfg(feature = "server")]
fn ensure_limiter_gc() {
    static SPAWNED: std::sync::Once = std::sync::Once::new();
    SPAWNED.call_once(|| {
        // 非 #[tokio::test] 单测无运行时，tokio::spawn 会 panic 并毒化 Once；静默跳过。
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let interval = limiter_gc_interval();
        crate::tasks::spawn_supervised("rate_limit_gc", async move {
            loop {
                tokio::time::sleep(interval).await;
                for limiter in LIMITERS.all() {
                    limiter.retain_recent();
                }
            }
        });
    });
}

#[cfg(feature = "server")]
fn check_key(limiter: &IpLimiter, ip: &str, msg: &'static str) -> Result<(), &'static str> {
    ensure_limiter_gc();
    limiter
        .check_key(&ip.to_string())
        .map(|_| ())
        .map_err(|_| msg)
}

#[cfg(feature = "server")]
/// 检查评论请求是否超出限流阈值。
pub fn check_comment_limit(ip: &str) -> Result<(), String> {
    check_key(&LIMITERS.comment, ip, "评论过于频繁，请稍后再试").map_err(str::to_string)
}

#[cfg(feature = "server")]
/// 检查评论图片上传的双层速率限制（每秒突发 + 每日总额）。
///
/// 两层任一被限即拒绝。评论区允许匿名上传，日限额是防磁盘耗尽的关键防线。
pub fn check_comment_upload_limit(ip: &str) -> Result<(), String> {
    check_key(&LIMITERS.comment_upload, ip, "上传过于频繁，请稍后再试").map_err(str::to_string)?;
    check_key(
        &LIMITERS.comment_upload_daily,
        ip,
        "今日上传次数已达上限，请明天再试",
    )
    .map_err(str::to_string)
}

#[cfg(feature = "server")]
/// 检查图片访问请求限流；超限时返回带 `Retry-After`（至少 1s）的 429 响应。
pub fn check_image_limit(ip: &str) -> Result<(), Box<Response>> {
    ensure_limiter_gc();
    LIMITERS
        .image
        .check_key(&ip.to_string())
        .map(|_| ())
        .map_err(|not_until| {
            let wait = not_until.wait_time_from(governor::clock::DefaultClock::default().now());
            let secs = (wait.as_millis() as u64).div_ceil(1000).max(1);
            Box::new(
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [(axum::http::header::RETRY_AFTER, secs.to_string())],
                )
                    .into_response(),
            )
        })
}

#[cfg(feature = "server")]
async fn trusted_proxy_count() -> usize {
    crate::api::settings::runtime_security_settings()
        .await
        .trusted_proxy_count as usize
}

#[cfg(feature = "server")]
fn is_valid_ip(ip: &str) -> bool {
    ip.parse::<std::net::IpAddr>().is_ok()
}

/// 从 `X-Forwarded-For` 按可信段数提取真实客户端 IP（取右侧第 `trusted_proxy_count + 1` 段）。
///
/// 安全约束：`TRUSTED_PROXY_COUNT` 必须等于 XFF 中真实客户端 IP 右侧的段数
/// （配大可被客户端伪造段绕过限流，配小会选中代理 IP 导致用户共享桶）；
/// 段数不足时返回 `None` 回退 `X-Real-IP`。源站须仅接受上游代理回源。
#[cfg(feature = "server")]
fn ip_from_x_forwarded_for(value: &str, trusted_proxy_count: usize) -> Option<String> {
    // X-Forwarded-For 格式：client, proxy1, proxy2, ..., proxyN
    // 越靠右的地址离服务端越近。
    let parts: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if trusted_proxy_count == 0 || parts.len() <= trusted_proxy_count {
        return None;
    }

    // 真实客户端 IP 位于右侧第 trusted_proxy_count + 1 个。
    let idx = parts.len() - 1 - trusted_proxy_count;
    let ip = parts[idx].to_string();
    if is_valid_ip(&ip) {
        Some(ip)
    } else {
        None
    }
}

#[cfg(feature = "server")]
fn ip_from_x_real_ip(value: &str) -> Option<String> {
    let ip = value.trim().to_string();
    if is_valid_ip(&ip) {
        Some(ip)
    } else {
        None
    }
}

#[cfg(feature = "server")]
fn get_client_ip_internal(
    headers: &http::HeaderMap,
    trusted: usize,
    peer: Option<std::net::SocketAddr>,
) -> String {
    if trusted > 0 {
        if let Some(value) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(ip) = ip_from_x_forwarded_for(value, trusted) {
                return ip;
            }
        }

        if let Some(ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .and_then(ip_from_x_real_ip)
        {
            return ip;
        }
    }

    if let Some(addr) = peer {
        return addr.ip().to_string();
    }

    // 落到 unknown 是预期的常见路径（TRUSTED_PROXY_COUNT=0 + server function 无 TCP
    // 对端地址），每个请求都打 WARN 会淹没日志，故进程级仅警告一次。
    static UNKNOWN_IP_WARNED: Once = Once::new();
    UNKNOWN_IP_WARNED.call_once(|| {
        tracing::warn!(
            "无法获取客户端真实 IP（TRUSTED_PROXY_COUNT=0 不解析代理头，\
             且当前上下文无 TCP 对端地址，通常为 server function），限流将按 'unknown' 键聚合"
        );
    });
    "unknown".to_string()
}

#[cfg(feature = "server")]
/// 根据可信代理段数从请求头中提取客户端 IP，并校验 IP 合法性。
///
/// 当未配置可信代理时，不会信任任何 `X-Forwarded-For` / `X-Real-IP` 头，
/// 而是直接返回 `peer` 中的 TCP 对端地址（如果提供）。
pub async fn get_client_ip_with_peer(
    headers: &http::HeaderMap,
    peer: Option<std::net::SocketAddr>,
) -> String {
    get_client_ip_internal(headers, trusted_proxy_count().await, peer)
}
#[cfg(feature = "server")]
/// 使用「站点配置 → 安全」面板的可信代理段数提取客户端 IP。
///
/// 适用于 Leptos server function 等无法获取 `ConnectInfo` 的场景。
/// 生产环境建议配合反向代理与设置面板的 TRUSTED_PROXY_COUNT 使用。
pub async fn get_client_ip(headers: &http::HeaderMap) -> String {
    get_client_ip_internal(headers, trusted_proxy_count().await, None)
}

#[cfg(feature = "server")]
/// 检查严格限流（登录/注册等）；`"unknown"` 改用宽松桶避免无反代时共享桶误杀。
pub fn check_strict_limit(ip: &str) -> Result<(), String> {
    let (limiter, msg) = if ip == "unknown" {
        (&LIMITERS.unknown_bucket, "服务繁忙，请稍后再试")
    } else {
        (&LIMITERS.strict, "请求过于频繁，请稍后再试")
    };
    check_key(limiter, ip, msg).map_err(str::to_string)
}

#[cfg(feature = "server")]
/// 检查搜索建议请求是否超出限流阈值；无法识别 IP 时与 strict 一样落到 unknown 宽松桶。
pub fn check_suggest_limit(ip: &str) -> Result<(), String> {
    let limiter = if ip == "unknown" {
        &LIMITERS.unknown_bucket
    } else {
        &LIMITERS.suggest
    };
    check_key(limiter, ip, "搜索过于频繁，请稍后再试").map_err(str::to_string)
}

#[cfg(feature = "server")]
/// MCP 令牌解析前的每 IP 限流；"unknown" 作为普通键，不与 strict/unknown 桶共享额度。
pub fn check_mcp_preauth_limit(ip: &str) -> Result<(), &'static str> {
    check_key(&LIMITERS.mcp_preauth, ip, "请求过于频繁，请稍后再试")
}

#[cfg(feature = "server")]
/// 检查上传请求是否超出限流阈值。
pub fn check_upload_limit(ip: &str) -> Result<(), String> {
    check_key(&LIMITERS.upload, ip, "上传过于频繁，请稍后再试").map_err(str::to_string)
}

#[cfg(feature = "server")]
/// 检查代码执行请求的双层速率限制（每秒突发 + 每日总额）。
///
/// 两层任一被限即拒绝。返回中文错误消息，供 server function 直接透传给前端。
pub fn check_code_exec_limit(ip: &str) -> Result<(), String> {
    check_key(&LIMITERS.code_exec, ip, "请求过于频繁，请稍后再试").map_err(str::to_string)?;
    check_key(
        &LIMITERS.code_exec_daily,
        ip,
        "今日运行次数已达上限，请明天再试",
    )
    .map_err(str::to_string)
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use http::HeaderMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn assert_burst_blocked<E>(
        attempts: usize,
        max_allowed: usize,
        mut check: impl FnMut() -> Result<(), E>,
    ) {
        let (mut allowed, mut blocked) = (0, false);
        for _ in 0..attempts {
            match check() {
                Ok(()) => allowed += 1,
                Err(_) => {
                    blocked = true;
                    break;
                }
            }
        }
        assert!(blocked, "limiter should block after burst");
        assert!(
            allowed <= max_allowed,
            "allowed {allowed} exceeded max_allowed {max_allowed}"
        );
    }

    #[test]
    fn client_ip_extraction_cases() {
        let p = |a, b, c, d| {
            Some(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
                12345,
            ))
        };
        let cases = [
            (Some("1.2.3.4, 5.6.7.8"), None, 1, None, "1.2.3.4"),
            (
                Some("1.2.3.4, 5.6.7.8, 9.10.11.12"),
                None,
                2,
                None,
                "1.2.3.4",
            ),
            (Some("1.2.3.4, 5.6.7.8"), None, 0, None, "unknown"),
            (
                Some("1.2.3.4, 5.6.7.8"),
                None,
                0,
                p(127, 0, 0, 1),
                "127.0.0.1",
            ),
            (None, Some("9.8.7.6"), 1, None, "9.8.7.6"),
            (None, Some("9.8.7.6"), 0, p(192, 168, 1, 1), "192.168.1.1"),
            (
                Some("1.1.1.1, 2.2.2.2"),
                Some("3.3.3.3"),
                1,
                None,
                "1.1.1.1",
            ),
            (None, None, 1, None, "unknown"),
            (Some("1.2.3.4"), None, 2, None, "unknown"),
            (Some("1.2.3.4, 5.6.7.8"), None, 2, None, "unknown"),
            (Some(" , 1.2.3.4 , 5.6.7.8 , "), None, 1, None, "1.2.3.4"),
            (Some("not-an-ip, 5.6.7.8"), None, 1, None, "unknown"),
            (None, Some("not-an-ip"), 1, None, "unknown"),
            (
                Some("1.2.3.4, 5.6.7.8"),
                None,
                1,
                p(127, 0, 0, 1),
                "1.2.3.4",
            ),
        ];
        for (xff, real, trusted, peer_addr, expected) in cases {
            let mut headers = HeaderMap::new();
            if let Some(v) = xff {
                headers.insert("x-forwarded-for", v.parse().unwrap());
            }
            if let Some(v) = real {
                headers.insert("x-real-ip", v.parse().unwrap());
            }
            assert_eq!(
                get_client_ip_internal(&headers, trusted, peer_addr),
                expected
            );
        }
    }

    #[tokio::test]
    async fn get_client_ip_defaults_to_unknown_without_db() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "1.2.3.4, 5.6.7.8".parse().unwrap());
        assert_eq!(get_client_ip(&headers).await, "unknown");
    }

    #[test]
    #[serial_test::serial]
    fn check_strict_unknown_ip_uses_lenient_bucket() {
        for _ in 0..20 {
            assert!(
                check_strict_limit("unknown").is_ok(),
                "unknown bucket should allow small bursts, not hit strict 1 req/s limit"
            );
        }
    }

    #[test]
    #[serial_test::serial]
    fn check_strict_real_ip_uses_strict_bucket() {
        assert_burst_blocked(50, 6, || check_strict_limit("198.51.100.42"));
    }

    #[test]
    #[serial_test::serial]
    fn check_mcp_preauth_blocks_after_burst() {
        assert_burst_blocked(200, 101, || check_mcp_preauth_limit("198.51.100.77"));
    }
}
