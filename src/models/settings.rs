//! 回收站与站点配置模型。

macro_rules! settings_field_const {
    ($ty:ty, (const $name:ident = $val:expr)) => {
        pub const $name: $ty = $val;
    };
    ($ty:ty, (str $name:ident = $val:expr)) => {
        pub const $name: &str = $val;
    };
    ($ty:ty, ($val:expr)) => {};
}

macro_rules! settings_field_default {
    ((const $name:ident = $_val:expr)) => {
        $name
    };
    ((str $name:ident = $_val:expr)) => {
        $name.to_string()
    };
    (($val:expr)) => {
        $val
    };
}

/// 定义配置结构、`DEFAULT_*` 常量与 `Default` 实现。
macro_rules! define_settings {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $(
                $(#[$fmeta:meta])*
                $field:ident : $ty:ty = $spec:tt
            ),* $(,)?
        }
    ) => {
        $( settings_field_const!($ty, $spec); )*

        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        pub struct $name {
            $(
                $(#[$fmeta])*
                pub $field: $ty,
            )*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $( $field: settings_field_default!($spec), )*
                }
            }
        }
    };
}

/// 为配置结构声明上下界常量与对应钳制方法。
macro_rules! impl_clamps {
    ($ty:ident { $($item:tt)* }) => {
        impl_clamps!(@consts $($item)*);
        impl $ty {
            impl_clamps!(@methods $($item)*);
        }
    };
    (@consts) => {};
    (@consts $fn_name:ident($t:ty) = [$min:ident = $min_val:expr, $max:ident = $max_val:expr] $(else $_nan:expr)?; $($rest:tt)*) => {
        pub const $min: $t = $min_val;
        pub const $max: $t = $max_val;
        impl_clamps!(@consts $($rest)*);
    };
    (@consts $fn_name:ident($t:ty) = [$min:ident, $max:ident = $max_val:expr]; $($rest:tt)*) => {
        pub const $max: $t = $max_val;
        impl_clamps!(@consts $($rest)*);
    };
    (@consts $fn_name:ident($t:ty) = min ($min:ident = $min_val:expr); $($rest:tt)*) => {
        pub const $min: $t = $min_val;
        impl_clamps!(@consts $($rest)*);
    };
    (@consts $fn_name:ident($t:ty) = min $min:expr; $($rest:tt)*) => {
        impl_clamps!(@consts $($rest)*);
    };
    (@consts $fn_name:ident($t:ty) = max ($max:ident = $max_val:expr); $($rest:tt)*) => {
        pub const $max: $t = $max_val;
        impl_clamps!(@consts $($rest)*);
    };
    (@consts $fn_name:ident($t:ty) = max $max:expr; $($rest:tt)*) => {
        impl_clamps!(@consts $($rest)*);
    };

    (@methods) => {};
    (@methods $fn_name:ident($t:ty) = [$min:ident = $_min_val:expr, $max:ident = $_max_val:expr]; $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.clamp($min, $max)
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = [$min:ident = $_min_val:expr, $max:ident = $_max_val:expr] else $nan:expr; $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            if v.is_nan() { $nan } else { v.clamp($min, $max) }
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = [$min:ident, $max:ident = $_max_val:expr]; $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.clamp($min, $max)
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = min ($min:ident = $_min_val:expr); $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.max($min)
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = min $min:expr; $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.max($min)
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = max ($max:ident = $_max_val:expr); $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.min($max)
        }
        impl_clamps!(@methods $($rest)*);
    };
    (@methods $fn_name:ident($t:ty) = max $max:expr; $($rest:tt)*) => {
        pub fn $fn_name(v: $t) -> $t {
            v.min($max)
        }
        impl_clamps!(@methods $($rest)*);
    };
}

// ============================================================================
// 回收站 / 备份 / 上传
// ============================================================================

define_settings! {
    /// 回收站配置。
    pub struct TrashSettings {
        auto_purge_enabled: bool = (const DEFAULT_AUTO_PURGE_ENABLED = false),
        retention_days: i32 = (const DEFAULT_RETENTION_DAYS = 30),
    }
}

impl_clamps!(TrashSettings {
    clamp_retention(i32) = [MIN_RETENTION_DAYS = 1, MAX_RETENTION_DAYS = 365];
});

define_settings! {
    /// 自动备份配置。
    pub struct BackupSettings {
        auto_enabled: bool = (const DEFAULT_BACKUP_AUTO_ENABLED = false),
        /// 每天执行时间（UTC，"HH:MM"）。面板负责浏览器本地时区转换。
        time_utc: String = (str DEFAULT_BACKUP_TIME_UTC = "04:00"),
        retention_count: i32 = (const DEFAULT_BACKUP_RETENTION_COUNT = 30),
        include_uploads: bool = (const DEFAULT_BACKUP_INCLUDE_UPLOADS = true),
    }
}

impl_clamps!(BackupSettings {
    clamp_retention(i32) = [MIN_BACKUP_RETENTION_COUNT = 1, MAX_BACKUP_RETENTION_COUNT = 365];
});

impl BackupSettings {
    /// 校验 "HH:MM" 是否合法（env 播种等需要严格拒绝脏输入的场景用）。
    pub fn is_valid_time_utc(s: &str) -> bool {
        parse_hhmm(s).is_some()
    }

    /// 规范化 "HH:MM"：容忍单数字与前后空白，输出零填充；非法输入回退默认时间。
    pub fn normalize_time_utc(s: &str) -> String {
        match parse_hhmm(s) {
            Some((h, m)) => format!("{h:02}:{m:02}"),
            None => DEFAULT_BACKUP_TIME_UTC.to_string(),
        }
    }

    /// 计算启用时下一次执行时刻（UTC）。`time_utc` 非法时返回 `None`。
    pub fn next_run_after(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<chrono::DateTime<chrono::Utc>> {
        let (h, m) = parse_hhmm(&self.time_utc)?;
        let today = now.date_naive();
        let today_at = today.and_hms_opt(h as u32, m as u32, 0)?.and_utc();
        if today_at > now {
            Some(today_at)
        } else {
            Some(
                today
                    .succ_opt()?
                    .and_hms_opt(h as u32, m as u32, 0)?
                    .and_utc(),
            )
        }
    }
}

fn parse_hhmm(s: &str) -> Option<(u8, u8)> {
    let mut parts = s.trim().split(':');
    let h: u8 = parts.next()?.trim().parse().ok()?;
    let m: u8 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

/// 最近一次自动备份结果（落库 settings 键，重启后可查）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LastBackupRun {
    pub at: String,
    pub ok: bool,
    pub file: Option<String>,
    pub error: Option<String>,
}

/// `get_backup_settings` 的响应：设置 + 上次结果 + 下次执行时间。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackupSettingsView {
    pub settings: BackupSettings,
    pub last_run: Option<LastBackupRun>,
    pub next_run_at: Option<String>,
}

fn default_upload_max_file_size_mb() -> u32 {
    DEFAULT_UPLOAD_MAX_FILE_SIZE_MB
}

fn default_note_upload_max_file_size_mb() -> u32 {
    DEFAULT_NOTE_UPLOAD_MAX_FILE_SIZE_MB
}

define_settings! {
    /// 图片与素材上传配置（即时生效，仅 admin 可见/可改）。
    pub struct UploadSettings {
        concurrency: i32 = (const DEFAULT_UPLOAD_CONCURRENCY = 3),
        #[serde(default = "default_upload_max_file_size_mb")]
        max_file_size_mb: u32 = (const DEFAULT_UPLOAD_MAX_FILE_SIZE_MB = 5),
        #[serde(default = "default_note_upload_max_file_size_mb")]
        note_max_file_size_mb: u32 = (const DEFAULT_NOTE_UPLOAD_MAX_FILE_SIZE_MB = 5),
    }
}

impl_clamps!(UploadSettings {
    clamp_concurrency(i32) = [MIN_UPLOAD_CONCURRENCY = 1, MAX_UPLOAD_CONCURRENCY = 8];
    clamp_max_file_size_mb(u32) = [MIN_UPLOAD_MAX_FILE_SIZE_MB = 1, MAX_UPLOAD_MAX_FILE_SIZE_MB = 100];
    clamp_note_max_file_size_mb(u32) = [MIN_NOTE_UPLOAD_MAX_FILE_SIZE_MB = 1, MAX_NOTE_UPLOAD_MAX_FILE_SIZE_MB = 100];
});

impl UploadSettings {
    /// 文章、素材与 MCP 单图体积上限（字节）。
    pub fn max_file_size_bytes(&self) -> usize {
        Self::clamp_max_file_size_mb(self.max_file_size_mb) as usize * 1024 * 1024
    }

    /// 笔记编辑器直接上传的单图体积上限（字节）。
    pub fn note_max_file_size_bytes(&self) -> usize {
        Self::clamp_note_max_file_size_mb(self.note_max_file_size_mb) as usize * 1024 * 1024
    }
}

// ============================================================================
// 站点公开配置
// ============================================================================

pub const DEFAULT_HOME_TITLE: &str = "慢慢读源码，";
pub const DEFAULT_HOME_SUBTITLE: &str = "认真写长文。";
pub const DEFAULT_HOME_INTRO: &str =
    "Rust、Go 与前端工程的源码剖析和长文笔记。每一篇，都试着把一个实现讲清楚。";
pub const DEFAULT_SITE_DESCRIPTION: &str = "Rust、Go 与前端工程的源码剖析和长文笔记。";

pub const MAX_SITE_GITHUB_URL_LEN: usize = 500;
pub const MAX_SITE_DESCRIPTION_LEN: usize = 120;
pub const MAX_HOME_TITLE_LEN: usize = 40;
pub const MAX_HOME_INTRO_LEN: usize = 200;

define_settings! {
    /// 站点公开配置（前台展示用，所有访客可见）。
    ///
    /// 文案字段存原值，空字符串表示使用默认文案，
    /// 前台通过 [`SiteSettings::home_tagline`] 与 [`SiteSettings::description`] 取展示值。
    pub struct SiteSettings {
        github_url: String = (str DEFAULT_SITE_GITHUB_URL = ""),
        #[serde(default)]
        home_title: String = (String::new()),
        #[serde(default)]
        home_subtitle: String = (String::new()),
        #[serde(default)]
        home_intro: String = (String::new()),
        #[serde(default)]
        site_description: String = (String::new()),
    }
}

/// 首页开场的展示文案。
#[derive(Debug, Clone, PartialEq)]
pub struct HomeTagline {
    pub title: String,
    pub subtitle: String,
    pub intro: String,
}

impl SiteSettings {
    /// 首页标语的展示值。未配置标题时两行都用默认文案；配置了标题时第二行按原值，
    /// 可以留空只显示一行。简介为空时用默认文案。
    pub fn home_tagline(&self) -> HomeTagline {
        let (title, subtitle) = if self.home_title.is_empty() {
            (DEFAULT_HOME_TITLE, DEFAULT_HOME_SUBTITLE)
        } else {
            (self.home_title.as_str(), self.home_subtitle.as_str())
        };
        let intro = if self.home_intro.is_empty() {
            DEFAULT_HOME_INTRO
        } else {
            &self.home_intro
        };
        HomeTagline {
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            intro: intro.to_string(),
        }
    }

    /// 站点简介的展示值，未配置时用默认文案。
    pub fn description(&self) -> &str {
        if self.site_description.is_empty() {
            DEFAULT_SITE_DESCRIPTION
        } else {
            &self.site_description
        }
    }

    /// 规范化全部字段，写入前调用。
    pub fn normalized(&self) -> Self {
        Self {
            github_url: Self::normalize_github_url(&self.github_url),
            home_title: Self::normalize_home_text(&self.home_title, MAX_HOME_TITLE_LEN),
            home_subtitle: Self::normalize_home_text(&self.home_subtitle, MAX_HOME_TITLE_LEN),
            home_intro: Self::normalize_home_text(&self.home_intro, MAX_HOME_INTRO_LEN),
            site_description: Self::normalize_home_text(
                &self.site_description,
                MAX_SITE_DESCRIPTION_LEN,
            ),
        }
    }

    /// 规范化首页标语文本：合并空白与换行为单个空格，再按字符数截断。
    pub fn normalize_home_text(text: &str, max_chars: usize) -> String {
        let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
        joined.chars().take(max_chars).collect()
    }

    /// 规范化 GitHub 链接：trim、截断、补全 scheme（同时中和 `javascript:`/`data:` 等危险 scheme）。
    pub fn normalize_github_url(url: &str) -> String {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let limited: String = trimmed.chars().take(MAX_SITE_GITHUB_URL_LEN).collect();
        if limited.starts_with("http://") || limited.starts_with("https://") {
            limited
        } else {
            format!("https://{limited}")
        }
    }
}

// ============================================================================
// 即时生效配置：安全 / 图片磁盘缓存 / 孤儿素材清理
// ============================================================================

define_settings! {
    /// 安全配置（CSRF 可信源、cookie Secure 标志、真实 IP 提取、并发会话上限）。
    pub struct SecuritySettings {
        app_base_url: String = (str DEFAULT_APP_BASE_URL = ""),
        cookie_secure: bool = (const DEFAULT_COOKIE_SECURE = false),
        trusted_proxy_count: u32 = (const DEFAULT_TRUSTED_PROXY_COUNT = 0),
        max_sessions_per_user: u32 = (const DEFAULT_MAX_SESSIONS_PER_USER = 5),
    }
}

impl_clamps!(SecuritySettings {
    clamp_trusted_proxy_count(u32) = max (MAX_TRUSTED_PROXY_COUNT = 10);
    clamp_max_sessions(u32) = [MIN_MAX_SESSIONS_PER_USER = 1, MAX_MAX_SESSIONS_PER_USER = 100];
});

impl SecuritySettings {
    /// 规范化并校验 APP_BASE_URL：trim 后为空表示未配置（返回空串）；否则必须以
    /// `http://` 或 `https://` 开头且带主机名，不合法返回 None。
    pub fn parse_app_base_url(url: &str) -> Option<String> {
        let url = url.trim();
        if url.is_empty() {
            return Some(String::new());
        }
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))?;
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let valid =
            !host.is_empty() && !host.starts_with(':') && !rest.chars().any(char::is_whitespace);
        valid.then(|| url.to_string())
    }
}

define_settings! {
    /// 图片磁盘缓存配置（uploads/.cache/ 的容量与保留策略）。
    pub struct ImageCacheSettings {
        disk_cache_max_mb: u32 = (const DEFAULT_IMAGE_DISK_CACHE_MAX_MB = 1024),
        disk_cache_max_age_hours: u32 = (const DEFAULT_IMAGE_DISK_CACHE_MAX_AGE_HOURS = 168),
    }
}

impl_clamps!(ImageCacheSettings {
    clamp_max_mb(u32) = [MIN_IMAGE_DISK_CACHE_MAX_MB = 1, MAX_IMAGE_DISK_CACHE_MAX_MB = 1_048_576];
    clamp_max_age_hours(u32) = [MIN_IMAGE_DISK_CACHE_MAX_AGE_HOURS = 1, MAX_IMAGE_DISK_CACHE_MAX_AGE_HOURS = 87_600];
});

define_settings! {
    /// 孤儿素材自动清理配置（uploads/ 中无引用的图片）。
    pub struct AssetPurgeSettings {
        auto_purge_enabled: bool = (const DEFAULT_ASSET_ORPHAN_PURGE_ENABLED = true),
        retention_days: i32 = (const DEFAULT_ASSET_ORPHAN_RETENTION_DAYS = 7),
    }
}

impl_clamps!(AssetPurgeSettings {
    clamp_retention(i32) = [MIN_ASSET_ORPHAN_RETENTION_DAYS = 1, MAX_ASSET_ORPHAN_RETENTION_DAYS = 365];
});

// ============================================================================
// 重启生效配置（Tier B）：限流 / WebP / 图片尺寸限制 / SSR 缓存 / 代码运行器
// ============================================================================

define_settings! {
    /// 限流配置（IP 与 MCP token 限流器的速率/突发/日限额与 GC 间隔，需重启生效）。
    pub struct RateLimitSettings {
        strict_per_sec: u32 = (const DEFAULT_RATE_LIMIT_STRICT_PER_SEC = 1),
        strict_burst: u32 = (const DEFAULT_RATE_LIMIT_STRICT_BURST = 5),
        upload_per_sec: u32 = (const DEFAULT_RATE_LIMIT_UPLOAD_PER_SEC = 2),
        upload_burst: u32 = (const DEFAULT_RATE_LIMIT_UPLOAD_BURST = 15),
        image_per_sec: u32 = (const DEFAULT_RATE_LIMIT_IMAGE_PER_SEC = 10),
        image_burst: u32 = (const DEFAULT_RATE_LIMIT_IMAGE_BURST = 50),
        comment_per_sec: u32 = (const DEFAULT_RATE_LIMIT_COMMENT_PER_SEC = 1),
        comment_burst: u32 = (const DEFAULT_RATE_LIMIT_COMMENT_BURST = 5),
        comment_upload_per_sec: u32 = (const DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_PER_SEC = 1),
        comment_upload_burst: u32 = (const DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_BURST = 5),
        comment_upload_daily: u32 = (const DEFAULT_RATE_LIMIT_COMMENT_UPLOAD_DAILY = 30),
        code_exec_per_sec: u32 = (const DEFAULT_RATE_LIMIT_CODE_EXEC_PER_SEC = 1),
        code_exec_burst: u32 = (const DEFAULT_RATE_LIMIT_CODE_EXEC_BURST = 3),
        code_exec_daily: u32 = (const DEFAULT_RATE_LIMIT_CODE_EXEC_DAILY = 50),
        unknown_per_sec: u32 = (const DEFAULT_RATE_LIMIT_UNKNOWN_PER_SEC = 30),
        unknown_burst: u32 = (const DEFAULT_RATE_LIMIT_UNKNOWN_BURST = 100),
        mcp_per_sec: u32 = (const DEFAULT_RATE_LIMIT_MCP_PER_SEC = 10),
        mcp_burst: u32 = (const DEFAULT_RATE_LIMIT_MCP_BURST = 30),
        mcp_upload_per_sec: u32 = (const DEFAULT_RATE_LIMIT_MCP_UPLOAD_PER_SEC = 2),
        mcp_upload_burst: u32 = (const DEFAULT_RATE_LIMIT_MCP_UPLOAD_BURST = 5),
        gc_interval_secs: u32 = (const DEFAULT_RATE_LIMIT_GC_INTERVAL_SECS = 300),
    }
}

impl_clamps!(RateLimitSettings {
    clamp_per_sec(u32) = [MIN_RATE_LIMIT_PER_SEC = 1, MAX_RATE_LIMIT_PER_SEC = 10_000];
    clamp_burst(u32) = min (MIN_RATE_LIMIT_BURST = 1);
    clamp_daily(u32) = min (MIN_RATE_LIMIT_DAILY = 1);
    clamp_gc_interval(u32) = min (MIN_RATE_LIMIT_GC_INTERVAL_SECS = 1);
});

define_settings! {
    /// WebP 有损编码配置（质量与方法，需重启生效）。
    pub struct WebpSettings {
        quality: f32 = (const DEFAULT_WEBP_QUALITY = 85.0),
        method: u32 = (const DEFAULT_WEBP_METHOD = 2),
    }
}

impl_clamps!(WebpSettings {
    clamp_quality(f32) = [MIN_WEBP_QUALITY = 0.0, MAX_WEBP_QUALITY = 100.0] else DEFAULT_WEBP_QUALITY;
    clamp_method(u32) = max (MAX_WEBP_METHOD = 6);
});

define_settings! {
    /// 图片处理尺寸限制与尺寸缓存配置（需重启生效）。
    pub struct ImageLimitSettings {
        max_dimension: u32 = (const DEFAULT_IMAGE_MAX_DIMENSION = 8192),
        max_pixels: u64 = (const DEFAULT_IMAGE_MAX_PIXELS = 50_000_000),
        dimensions_cache_ttl_secs: u64 = (const DEFAULT_IMAGE_DIMENSIONS_CACHE_TTL_SECS = 86400),
    }
}

impl_clamps!(ImageLimitSettings {
    clamp_max_dimension(u32) = min (MIN_IMAGE_MAX_DIMENSION = 512);
    clamp_max_pixels(u64) = min (MIN_IMAGE_MAX_PIXELS = 1_000_000);
    clamp_dimensions_cache_ttl_secs(u64) = min (MIN_IMAGE_DIMENSIONS_CACHE_TTL_SECS = 1);
});

/// 边缘缓存时长上限 7 天。清缓存失败时这就是陈旧上限，再长不划算。
pub const MAX_SSR_CACHE_EDGE_TTL_SECS: u64 = 7 * 24 * 3600;

define_settings! {
    /// 匿名公开页 HTML 缓存配置（需重启生效）。
    pub struct SsrCacheSettings {
        max_page_bytes: u64 = (const DEFAULT_SSR_CACHE_MAX_PAGE_BYTES = 2 * 1024 * 1024),
        edge_ttl_secs: u64 = (0),
    }
}

impl_clamps!(SsrCacheSettings {
    clamp_max_page_bytes(u64) = [MIN_SSR_CACHE_MAX_PAGE_BYTES = 64 * 1024, MAX_SSR_CACHE_MAX_PAGE_BYTES = 32 * 1024 * 1024];
    clamp_edge_ttl_secs(u64) = max MAX_SSR_CACHE_EDGE_TTL_SECS;
});

pub const MIN_RUNNER_MAX_BYTES: u64 = 1;

define_settings! {
    /// 代码运行器配置（资源限制与并发，需重启生效）。
    pub struct RunnerSettings {
        allow_network: bool = (const DEFAULT_RUNNER_ALLOW_NETWORK = false),
        max_concurrent: u32 = (const DEFAULT_RUNNER_MAX_CONCURRENT = 4),
        max_cpu_cores: f64 = (const DEFAULT_RUNNER_MAX_CPU_CORES = 2.0),
        max_memory_mb: u32 = (const DEFAULT_RUNNER_MAX_MEMORY_MB = 1024),
        max_timeout_secs: u32 = (const DEFAULT_RUNNER_MAX_TIMEOUT_SECS = 30),
        max_output_bytes: u64 = (const DEFAULT_RUNNER_MAX_OUTPUT_BYTES = 1_048_576),
        max_source_bytes: u64 = (const DEFAULT_RUNNER_MAX_SOURCE_BYTES = 65_536),
        queue_timeout_secs: u32 = (const DEFAULT_RUNNER_QUEUE_TIMEOUT_SECS = 30),
        task_ttl_secs: u32 = (const DEFAULT_RUNNER_TASK_TTL_SECS = 300),
        languages: Option<String> = (None),
    }
}

impl_clamps!(RunnerSettings {
    clamp_max_concurrent(u32) = [MIN_RUNNER_MAX_CONCURRENT = 1, MAX_RUNNER_MAX_CONCURRENT = 64];
    clamp_max_cpu_cores(f64) = [MIN_RUNNER_MAX_CPU_CORES = 0.1, MAX_RUNNER_MAX_CPU_CORES = 64.0] else DEFAULT_RUNNER_MAX_CPU_CORES;
    clamp_max_memory_mb(u32) = [MIN_RUNNER_MAX_MEMORY_MB = 16, MAX_RUNNER_MAX_MEMORY_MB = 65_536];
    clamp_max_timeout_secs(u32) = min (MIN_RUNNER_MAX_TIMEOUT_SECS = 1);
    clamp_max_output_bytes(u64) = [MIN_RUNNER_MAX_BYTES, MAX_RUNNER_MAX_OUTPUT_BYTES = 64 * 1024 * 1024];
    clamp_max_source_bytes(u64) = [MIN_RUNNER_MAX_BYTES, MAX_RUNNER_MAX_SOURCE_BYTES = 64 * 1024 * 1024];
    clamp_queue_timeout_secs(u32) = min MIN_RUNNER_MAX_TIMEOUT_SECS;
    clamp_task_ttl_secs(u32) = min 1;
});

impl RunnerSettings {
    /// 规范化语言白名单字符串：拆分、trim、转小写、去空；结果为空则返回 None。
    pub fn normalize_languages(s: &str) -> Option<String> {
        let parts: Vec<String> = s
            .split(',')
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        assert_eq!(
            TrashSettings::default(),
            TrashSettings {
                auto_purge_enabled: false,
                retention_days: 30
            }
        );
        assert_eq!(
            AssetPurgeSettings::default(),
            AssetPurgeSettings {
                auto_purge_enabled: true,
                retention_days: 7
            }
        );
        assert_eq!(
            BackupSettings::default(),
            BackupSettings {
                auto_enabled: false,
                time_utc: "04:00".into(),
                retention_count: 30,
                include_uploads: true,
            }
        );
        assert_eq!(
            UploadSettings::default(),
            UploadSettings {
                concurrency: 3,
                max_file_size_mb: 5,
                note_max_file_size_mb: 5,
            }
        );
        assert_eq!(
            UploadSettings::default().max_file_size_bytes(),
            5 * 1024 * 1024
        );
        assert_eq!(
            UploadSettings::default().note_max_file_size_bytes(),
            5 * 1024 * 1024
        );
        // 仅含旧字段时反序列化兼容默认值。
        let legacy: UploadSettings = serde_json::from_str(r#"{"concurrency":4}"#).unwrap();
        assert_eq!(
            legacy,
            UploadSettings {
                concurrency: 4,
                max_file_size_mb: 5,
                note_max_file_size_mb: 5,
            }
        );
        assert_eq!(SiteSettings::default().github_url, "");
        assert_eq!(
            SecuritySettings::default(),
            SecuritySettings {
                app_base_url: String::new(),
                cookie_secure: false,
                trusted_proxy_count: 0,
                max_sessions_per_user: 5,
            }
        );
        assert_eq!(
            ImageCacheSettings::default(),
            ImageCacheSettings {
                disk_cache_max_mb: 1024,
                disk_cache_max_age_hours: 168,
            }
        );
        assert_eq!(
            RateLimitSettings::default(),
            RateLimitSettings {
                strict_per_sec: 1,
                strict_burst: 5,
                upload_per_sec: 2,
                upload_burst: 15,
                image_per_sec: 10,
                image_burst: 50,
                comment_per_sec: 1,
                comment_burst: 5,
                comment_upload_per_sec: 1,
                comment_upload_burst: 5,
                comment_upload_daily: 30,
                code_exec_per_sec: 1,
                code_exec_burst: 3,
                code_exec_daily: 50,
                unknown_per_sec: 30,
                unknown_burst: 100,
                mcp_per_sec: 10,
                mcp_burst: 30,
                mcp_upload_per_sec: 2,
                mcp_upload_burst: 5,
                gc_interval_secs: 300,
            }
        );
        assert_eq!(
            WebpSettings::default(),
            WebpSettings {
                quality: 85.0,
                method: 2
            }
        );
        assert_eq!(
            ImageLimitSettings::default(),
            ImageLimitSettings {
                max_dimension: 8192,
                max_pixels: 50_000_000,
                dimensions_cache_ttl_secs: 86400,
            }
        );
        assert_eq!(
            SsrCacheSettings::default(),
            SsrCacheSettings {
                max_page_bytes: 2 * 1024 * 1024,
                edge_ttl_secs: 0,
            }
        );
        assert_eq!(
            RunnerSettings::default(),
            RunnerSettings {
                allow_network: false,
                max_concurrent: 4,
                max_cpu_cores: 2.0,
                max_memory_mb: 1024,
                max_timeout_secs: 30,
                max_output_bytes: 1_048_576,
                max_source_bytes: 65_536,
                queue_timeout_secs: 30,
                task_ttl_secs: 300,
                languages: None,
            }
        );
    }

    #[test]
    fn clamp_bounds_enforce_limits() {
        macro_rules! check {
            ($f:expr => $($i:expr => $o:expr),+ $(,)?) => {
                $( assert_eq!($f($i), $o, "{}({:?})", stringify!($f), $i); )+
            };
        }

        check!(TrashSettings::clamp_retention => -5 => MIN_RETENTION_DAYS, 0 => MIN_RETENTION_DAYS, MIN_RETENTION_DAYS => MIN_RETENTION_DAYS, 7 => 7, 30 => 30, MAX_RETENTION_DAYS => MAX_RETENTION_DAYS, 366 => MAX_RETENTION_DAYS, i32::MAX => MAX_RETENTION_DAYS);
        check!(AssetPurgeSettings::clamp_retention => 0 => MIN_ASSET_ORPHAN_RETENTION_DAYS, 7 => 7, 366 => MAX_ASSET_ORPHAN_RETENTION_DAYS);
        check!(BackupSettings::clamp_retention => 0 => MIN_BACKUP_RETENTION_COUNT, 30 => 30, 366 => MAX_BACKUP_RETENTION_COUNT);
        check!(UploadSettings::clamp_concurrency => -1 => MIN_UPLOAD_CONCURRENCY, 0 => MIN_UPLOAD_CONCURRENCY, 5 => 5, 9 => MAX_UPLOAD_CONCURRENCY, i32::MAX => MAX_UPLOAD_CONCURRENCY);
        check!(UploadSettings::clamp_max_file_size_mb => 0 => MIN_UPLOAD_MAX_FILE_SIZE_MB, 1 => 1, 20 => 20, 101 => MAX_UPLOAD_MAX_FILE_SIZE_MB, u32::MAX => MAX_UPLOAD_MAX_FILE_SIZE_MB);
        check!(UploadSettings::clamp_note_max_file_size_mb => 0 => MIN_NOTE_UPLOAD_MAX_FILE_SIZE_MB, 1 => 1, 15 => 15, 101 => MAX_NOTE_UPLOAD_MAX_FILE_SIZE_MB, u32::MAX => MAX_NOTE_UPLOAD_MAX_FILE_SIZE_MB);
        check!(SecuritySettings::clamp_trusted_proxy_count => 0 => 0, 3 => 3, 99 => MAX_TRUSTED_PROXY_COUNT);
        check!(SecuritySettings::clamp_max_sessions => 0 => MIN_MAX_SESSIONS_PER_USER, 5 => 5, u32::MAX => MAX_MAX_SESSIONS_PER_USER);
        check!(ImageCacheSettings::clamp_max_mb => 0 => MIN_IMAGE_DISK_CACHE_MAX_MB, 2048 => 2048, 1_048_576 => 1_048_576, u32::MAX => MAX_IMAGE_DISK_CACHE_MAX_MB);
        check!(ImageCacheSettings::clamp_max_age_hours => 0 => MIN_IMAGE_DISK_CACHE_MAX_AGE_HOURS, 720 => 720, 87_600 => 87_600, u32::MAX => MAX_IMAGE_DISK_CACHE_MAX_AGE_HOURS);
        check!(RateLimitSettings::clamp_per_sec => 0 => MIN_RATE_LIMIT_PER_SEC, 5 => 5, 10_000 => 10_000, u32::MAX => MAX_RATE_LIMIT_PER_SEC);
        check!(RateLimitSettings::clamp_burst => 0 => MIN_RATE_LIMIT_BURST, 15 => 15);
        check!(RateLimitSettings::clamp_daily => 0 => MIN_RATE_LIMIT_DAILY, 50 => 50);
        check!(RateLimitSettings::clamp_gc_interval => 0 => MIN_RATE_LIMIT_GC_INTERVAL_SECS, 300 => 300);
        check!(WebpSettings::clamp_quality => -1.0 => 0.0, 50.0 => 50.0, 150.0 => 100.0, f32::NAN => DEFAULT_WEBP_QUALITY);
        check!(WebpSettings::clamp_method => 0 => 0, 3 => 3, 9 => MAX_WEBP_METHOD);
        check!(ImageLimitSettings::clamp_max_dimension => 0 => MIN_IMAGE_MAX_DIMENSION, 2048 => 2048);
        check!(ImageLimitSettings::clamp_max_pixels => 0 => MIN_IMAGE_MAX_PIXELS, 99_999_999 => 99_999_999);
        check!(ImageLimitSettings::clamp_dimensions_cache_ttl_secs => 0 => MIN_IMAGE_DIMENSIONS_CACHE_TTL_SECS, 7200 => 7200);
        check!(SsrCacheSettings::clamp_max_page_bytes => 0 => MIN_SSR_CACHE_MAX_PAGE_BYTES, 1 << 20 => 1 << 20, u64::MAX => MAX_SSR_CACHE_MAX_PAGE_BYTES);
        check!(SsrCacheSettings::clamp_edge_ttl_secs => 0 => 0, 3600 => 3600, u64::MAX => MAX_SSR_CACHE_EDGE_TTL_SECS);
        check!(RunnerSettings::clamp_max_concurrent => 0 => MIN_RUNNER_MAX_CONCURRENT, 8 => 8, 999 => MAX_RUNNER_MAX_CONCURRENT);
        check!(RunnerSettings::clamp_max_cpu_cores => 0.0 => MIN_RUNNER_MAX_CPU_CORES, 4.0 => 4.0, 999.0 => MAX_RUNNER_MAX_CPU_CORES, f64::NAN => DEFAULT_RUNNER_MAX_CPU_CORES);
        check!(RunnerSettings::clamp_max_memory_mb => 0 => MIN_RUNNER_MAX_MEMORY_MB, 2048 => 2048, u32::MAX => MAX_RUNNER_MAX_MEMORY_MB);
        check!(RunnerSettings::clamp_max_timeout_secs => 0 => MIN_RUNNER_MAX_TIMEOUT_SECS, 120 => 120);
        check!(RunnerSettings::clamp_max_output_bytes => 0 => 1, DEFAULT_RUNNER_MAX_OUTPUT_BYTES => DEFAULT_RUNNER_MAX_OUTPUT_BYTES, 65_536 * 1024 => 65_536 * 1024, u64::MAX => MAX_RUNNER_MAX_OUTPUT_BYTES);
        check!(RunnerSettings::clamp_max_source_bytes => 0 => 1, DEFAULT_RUNNER_MAX_SOURCE_BYTES => DEFAULT_RUNNER_MAX_SOURCE_BYTES, 65_536 * 1024 => 65_536 * 1024, u64::MAX => MAX_RUNNER_MAX_SOURCE_BYTES);
        check!(RunnerSettings::clamp_queue_timeout_secs => 0 => MIN_RUNNER_MAX_TIMEOUT_SECS);
        check!(RunnerSettings::clamp_task_ttl_secs => 0 => 1);
    }

    #[test]
    fn site_settings_tagline_description_and_serde() {
        let tagline = SiteSettings::default().home_tagline();
        assert_eq!(tagline.title, DEFAULT_HOME_TITLE);
        assert_eq!(tagline.subtitle, DEFAULT_HOME_SUBTITLE);
        assert_eq!(tagline.intro, DEFAULT_HOME_INTRO);

        let custom = SiteSettings {
            home_title: "写点什么".into(),
            ..Default::default()
        }
        .home_tagline();
        assert_eq!(custom.title, "写点什么");
        assert_eq!(custom.subtitle, "");
        assert_eq!(custom.intro, DEFAULT_HOME_INTRO);

        assert_eq!(
            SiteSettings::default().description(),
            DEFAULT_SITE_DESCRIPTION
        );
        let normalized = SiteSettings {
            site_description: format!("  写长文\n{}", "字".repeat(200)),
            ..Default::default()
        }
        .normalized();
        assert!(normalized.site_description.starts_with("写长文 字"));
        assert_eq!(
            normalized.site_description.chars().count(),
            MAX_SITE_DESCRIPTION_LEN
        );

        let payload: SiteSettings =
            serde_json::from_str(r#"{"github_url":"https://github.com/x"}"#).unwrap();
        assert_eq!(payload.home_title, "");

        assert_eq!(
            SiteSettings::normalize_home_text("  慢慢读，\n  认真写  ", 40),
            "慢慢读， 认真写"
        );
        let long = "字".repeat(MAX_HOME_TITLE_LEN + 5);
        assert_eq!(
            SiteSettings::normalize_home_text(&long, MAX_HOME_TITLE_LEN)
                .chars()
                .count(),
            MAX_HOME_TITLE_LEN
        );
    }

    #[test]
    fn site_settings_normalize_github_url() {
        for (input, expected) in [
            ("", ""),
            ("   ", ""),
            (
                "github.com/DefectingCat/yggdrasil",
                "https://github.com/DefectingCat/yggdrasil",
            ),
            ("https://github.com/foo", "https://github.com/foo"),
            ("http://example.com", "http://example.com"),
            ("javascript:alert(1)", "https://javascript:alert(1)"),
            ("  github.com/x  ", "https://github.com/x"),
        ] {
            assert_eq!(SiteSettings::normalize_github_url(input), expected);
        }
        let long = "a".repeat(MAX_SITE_GITHUB_URL_LEN + 50);
        assert_eq!(
            SiteSettings::normalize_github_url(&long).len(),
            "https://".len() + MAX_SITE_GITHUB_URL_LEN
        );
    }

    #[test]
    fn backup_time_normalization_and_schedule() {
        use chrono::{TimeZone, Utc};

        for (input, expected) in [("4:5", "04:05"), (" 23:59 ", "23:59"), ("0:00", "00:00")] {
            assert_eq!(BackupSettings::normalize_time_utc(input), expected);
        }
        for bad in ["", "abc", "24:00", "12:60", "1:2:3", "-1:30", "12:", ":30"] {
            assert_eq!(
                BackupSettings::normalize_time_utc(bad),
                DEFAULT_BACKUP_TIME_UTC,
                "非法时间应回退默认: {bad:?}"
            );
        }

        let s = BackupSettings {
            time_utc: "04:00".into(),
            ..Default::default()
        };
        let same_day = Utc.with_ymd_and_hms(2026, 8, 10, 1, 30, 0).unwrap();
        assert_eq!(
            s.next_run_after(same_day),
            Some(Utc.with_ymd_and_hms(2026, 8, 10, 4, 0, 0).unwrap())
        );
        for past in [
            Utc.with_ymd_and_hms(2026, 8, 10, 4, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 8, 10, 23, 59, 59).unwrap(),
        ] {
            assert_eq!(
                s.next_run_after(past),
                Some(Utc.with_ymd_and_hms(2026, 8, 11, 4, 0, 0).unwrap())
            );
        }
        let invalid = BackupSettings {
            time_utc: "garbage".into(),
            ..Default::default()
        };
        assert!(invalid.next_run_after(same_day).is_none());
    }

    #[test]
    fn security_parse_app_base_url_requires_http_scheme_and_host() {
        let parse = SecuritySettings::parse_app_base_url;
        for (input, expected) in [
            ("  https://x.com ", Some("https://x.com")),
            ("http://localhost:8080/", Some("http://localhost:8080/")),
            ("", Some("")),
            ("   ", Some("")),
            ("localhost:8080", None),
            ("ftp://x.com", None),
            ("https://", None),
            ("https://:8080", None),
            ("https://x .com", None),
        ] {
            assert_eq!(parse(input).as_deref(), expected, "{input:?}");
        }
    }

    #[test]
    fn runner_normalize_languages() {
        assert!(RunnerSettings::normalize_languages("").is_none());
        assert!(RunnerSettings::normalize_languages("  ,,  ").is_none());
        assert_eq!(
            RunnerSettings::normalize_languages("Python, Node, RUST").as_deref(),
            Some("python,node,rust")
        );
        assert_eq!(
            RunnerSettings::normalize_languages("  go  ").as_deref(),
            Some("go")
        );
    }
}
