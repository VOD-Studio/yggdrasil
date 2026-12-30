use crate::models::settings::{
    DEFAULT_HOME_INTRO, DEFAULT_HOME_SUBTITLE, DEFAULT_HOME_TITLE, DEFAULT_SITE_DESCRIPTION,
    MAX_NOTE_UPLOAD_MAX_FILE_SIZE_MB, MAX_SSR_CACHE_EDGE_TTL_SECS, MAX_UPLOAD_MAX_FILE_SIZE_MB,
    MIN_NOTE_UPLOAD_MAX_FILE_SIZE_MB, MIN_UPLOAD_MAX_FILE_SIZE_MB,
};

const PROXY: &[(&str, &str)] = &[("0", "0"), ("1", "1"), ("2", "2"), ("3", "3")];
const UPLOAD: &[(&str, &str)] = &[
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("7", "7"),
    ("8", "8"),
];
const WEBP: &[(&str, &str)] = &[
    ("0", "0"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
];
const SESSIONS: &[(&str, &str)] = &[
    ("1", "1（仅单设备）"),
    ("3", "3"),
    ("5", "5（默认）"),
    ("10", "10"),
    ("20", "20"),
    ("50", "50"),
];

pub(super) struct Field {
    pub id: &'static str,
    pub key: &'static str,
    pub hint: &'static str,
    pub control: Control,
}

pub(super) enum Control {
    Text {
        class: &'static str,
        kind: &'static str,
        placeholder: &'static str,
        maxlength: u32,
    },
    Number {
        min: i64,
        max: i64,
        step: i64,
        unit: &'static str,
        divisor: i64,
    },
    Switch,
    Radio {
        label: &'static str,
        options: &'static [(&'static str, &'static str)],
    },
    Select(&'static [(&'static str, &'static str)]),
    Time,
    Range,
    Cpu,
}

pub(super) struct Row {
    pub label: &'static str,
    pub fields: Vec<Field>,
}

impl Row {
    fn new(label: &'static str, field: Field) -> Self {
        Self {
            label,
            fields: vec![field],
        }
    }
}

impl Field {
    fn new(id: &'static str, key: &'static str, hint: &'static str, control: Control) -> Self {
        Self {
            id,
            key,
            hint,
            control,
        }
    }

    fn plain(
        id: &'static str,
        key: &'static str,
        hint: &'static str,
        placeholder: &'static str,
        maxlength: u32,
    ) -> Self {
        Self::new(
            id,
            key,
            hint,
            Control::Text {
                class: "field field-block",
                kind: "text",
                placeholder,
                maxlength,
            },
        )
    }

    fn mono(
        id: &'static str,
        key: &'static str,
        hint: &'static str,
        placeholder: &'static str,
        kind: &'static str,
    ) -> Self {
        Self::new(
            id,
            key,
            hint,
            Control::Text {
                class: "field settings-mono",
                kind,
                placeholder,
                maxlength: 0,
            },
        )
    }

    fn number(
        id: &'static str,
        key: &'static str,
        bounds: (i64, i64, i64),
        unit: &'static str,
        hint: &'static str,
    ) -> Self {
        Self::scaled(id, key, bounds, unit, hint, 1)
    }

    fn scaled(
        id: &'static str,
        key: &'static str,
        (min, max, step): (i64, i64, i64),
        unit: &'static str,
        hint: &'static str,
        divisor: i64,
    ) -> Self {
        Self::new(
            id,
            key,
            hint,
            Control::Number {
                min,
                max,
                step,
                unit,
                divisor,
            },
        )
    }

    fn switch(key: &'static str, hint: &'static str) -> Self {
        Self::new("", key, hint, Control::Switch)
    }

    fn radio(
        key: &'static str,
        hint: &'static str,
        label: &'static str,
        options: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self::new("", key, hint, Control::Radio { label, options })
    }
}

pub(super) fn site() -> Vec<Row> {
    vec![
        Row::new("GitHub 链接", Field::mono("site-github-url", "github_url", "页脚右侧的 GitHub 图标，留空则不展示。可省略 https:// 前缀，保存时自动补全。", "github.com/你的用户名", "text")),
        Row::new("标语第一行", Field::plain("site-home-title", "home_title", "", DEFAULT_HOME_TITLE, 40)),
        Row::new("标语第二行", Field::plain("site-home-subtitle", "home_subtitle", "首页开场的两行标题，第二行为浅色。标题留空时使用默认文案；只填第一行则只显示一行。", DEFAULT_HOME_SUBTITLE, 40)),
        Row::new("首页简介", Field::plain("site-home-intro", "home_intro", "最多 200 字，换行会合并为空格。", DEFAULT_HOME_INTRO, 200)),
        Row::new("站点简介", Field::plain("site-description", "site_description", "一句话介绍本站，显示在友链页的「交换友链」信息里。", DEFAULT_SITE_DESCRIPTION, 200)),
    ]
}

pub(super) fn security() -> Vec<Row> {
    vec![
        Row::new("可信来源", Field::mono("sec-base-url", "app_base_url", "即 APP_BASE_URL，须带 http:// 或 https://，写请求的 CSRF 校验以它为准。留空时只要求来源主机与请求 Host 一致，生产环境建议显式设置。", "https://你的站点", "url")),
        Row::new("Cookie Secure", Field::switch("cookie_secure", "只在 HTTPS 下发送会话 Cookie。HTTPS 生产环境务必开启。")),
        Row::new("可信代理段数", Field::radio("trusted_proxy_count", "即 TRUSTED_PROXY_COUNT：X-Forwarded-For 中真实客户端 IP 右侧的段数，不等于代理层数。直连填 0；单层反代覆盖 XFF 并设置 X-Real-IP 时填 1；CDN + 源站反代填 1 而非 2。设大会允许伪造 IP 绕过限流。", "可信代理段数", PROXY)),
        Row::new("并发会话上限", Field::new("sec-sessions", "max_sessions_per_user", "单个账号同时保持登录的设备数，超出时最早的会话自动失效。", Control::Select(SESSIONS))),
    ]
}

pub(super) fn upload() -> Vec<Row> {
    vec![
        Row::new(
            "并发数",
            Field::radio(
                "concurrency",
                "弹窗按并发数自动拉开张间间隔，聚合速率始终与上传限流对齐，不会触发 429。",
                "上传并发数",
                UPLOAD,
            ),
        ),
        Row::new(
            "文章与素材单图上限",
            Field::number(
                "upload-max-mb",
                "max_file_size_mb",
                (
                    MIN_UPLOAD_MAX_FILE_SIZE_MB as i64,
                    MAX_UPLOAD_MAX_FILE_SIZE_MB as i64,
                    1,
                ),
                "MB",
                "文章编辑器、封面图、素材库、头像及 MCP 上传的单图上限（评论区匿名上传仍封顶 5 MB）。默认 5 MB；若经反代部署，请确保代理请求体上限（如 nginx client_max_body_size）不低于此值。",
            ),
        ),
        Row::new(
            "笔记单图上限",
            Field::number(
                "note-upload-max-mb",
                "note_max_file_size_mb",
                (
                    MIN_NOTE_UPLOAD_MAX_FILE_SIZE_MB as i64,
                    MAX_NOTE_UPLOAD_MAX_FILE_SIZE_MB as i64,
                    1,
                ),
                "MB",
                "笔记编辑器直接上传的单图上限（原图随数据库保存，不经 WebP 转码）。默认 5 MB；调大前请确认数据库空间与反代上限。",
            ),
        ),
    ]
}

pub(super) fn cache() -> Vec<Row> {
    vec![
        Row::new(
            "最大容量",
            Field::number(
                "cache-max-mb",
                "disk_cache_max_mb",
                (1, 1_048_576, 128),
                "MB",
                "超限时按修改时间删除最旧的缓存文件。默认 1024 MB。",
            ),
        ),
        Row::new(
            "最长保留",
            Field::number(
                "cache-max-age",
                "disk_cache_max_age_hours",
                (1, 87_600, 24),
                "小时",
                "超期的缓存文件优先删除。默认 168 小时（7 天）。",
            ),
        ),
    ]
}

pub(super) fn page_cache() -> Vec<Row> {
    vec![
        Row::new("单页上限", Field::scaled("ssr-cache-max-page", "max_page_bytes", (64, 32_768, 256), "KB", "渲染后更大的页面不缓存，每次请求重新渲染。默认 2048 KB。", 1024)),
        Row::new("边缘缓存时长", Field::number("ssr-cache-edge-ttl", "edge_ttl_secs", (0, MAX_SSR_CACHE_EDGE_TTL_SECS as i64, 60), "秒", "同一批页面在 CDN 节点缓存多久（s-maxage），浏览器仍每次校验。0 表示不让 CDN 缓存。内容变更后清 EdgeOne 缓存需要服务器配置腾讯云凭据，否则只能等过期。")),
    ]
}

pub(super) fn image() -> Vec<Row> {
    vec![
        Row::new(
            "质量系数",
            Field::new(
                "webp-quality",
                "quality",
                "0 体积最小，100 质量最好。默认 85。",
                Control::Range,
            ),
        ),
        Row::new(
            "编码方法",
            Field::radio("method", "越大压缩率越高、越慢。默认 2。", "编码方法", WEBP),
        ),
        Row::new(
            "单边最大尺寸",
            Field::number(
                "img-dim",
                "max_dimension",
                (512, 65_535, 512),
                "像素",
                "上传与动态缩放的宽、高上限。默认 8192。",
            ),
        ),
        Row::new(
            "总像素上限",
            Field::scaled(
                "img-px",
                "max_pixels",
                (1, 1_000, 1),
                "百万",
                "决定单图解码内存（像素 × 4 + 1 MB）。默认 50 百万，约 7000 × 7000。",
                1_000_000,
            ),
        ),
        Row::new(
            "尺寸缓存",
            Field::scaled(
                "img-ttl",
                "dimensions_cache_ttl_secs",
                (1, 8_760, 1),
                "小时",
                "图片宽高的缓存时长，用于预留图片位置。默认 24 小时。",
                3600,
            ),
        ),
    ]
}

pub(super) fn purge() -> Vec<Row> {
    vec![
        Row::new("启用自动清理", Field::switch("auto_purge_enabled", "关闭后未引用图片一直保留，需要在素材页手动清理。评论区允许匿名传图，建议保持开启。")),
        Row::new("保留天数", Field::number("asset-purge-days", "retention_days", (1, 365, 1), "天", "上传满这么多天仍未被引用才会删除，以免误删还没保存的草稿里的图片。")),
    ]
}

pub(super) fn trash() -> Vec<Row> {
    vec![
        Row::new(
            "启用自动清理",
            Field::switch("auto_purge_enabled", "关闭后需要在回收站手动彻底删除。"),
        ),
        Row::new(
            "保留天数",
            Field::number(
                "trash-days",
                "retention_days",
                (1, 365, 1),
                "天",
                "回收站列表据此显示每篇的剩余天数。",
            ),
        ),
    ]
}

pub(super) fn backup() -> Vec<Row> {
    vec![
        Row::new(
            "启用定时备份",
            Field::switch("auto_enabled", "保存后调度任务立即按新时间重排。"),
        ),
        Row::new(
            "执行时间",
            Field::new(
                "backup-time",
                "time_utc",
                "按本地时间显示与编辑，服务端以 UTC 保存。",
                Control::Time,
            ),
        ),
        Row::new(
            "保留份数",
            Field::number(
                "backup-retention",
                "retention_count",
                (1, 365, 1),
                "份",
                "仅通过完整导出检查的自动备份计入份数；超出时从最旧的备份及配对素材包开始删除。",
            ),
        ),
        Row::new(
            "包含 uploads",
            Field::switch(
                "include_uploads",
                "同时打包上传的素材（tar.gz，跳过可重建的缓存）。",
            ),
        ),
    ]
}

pub(super) fn runner() -> Vec<Row> {
    vec![
        Row::new(
            "允许容器联网",
            Field::switch(
                "allow_network",
                "开启后读者运行的代码可以访问网络，有安全风险。",
            ),
        ),
        Row::new(
            "最大并发任务",
            Field::number("runner-concurrent", "max_concurrent", (1, 64, 1), "个", ""),
        ),
        Row::new(
            "CPU",
            Field::new(
                "runner-cpu",
                "max_cpu_cores",
                "每个任务可用的 CPU 核数，可以是小数。",
                Control::Cpu,
            ),
        ),
        Row::new(
            "内存",
            Field::number("runner-mem", "max_memory_mb", (16, 65_536, 64), "MB", ""),
        ),
        Row::new(
            "执行超时",
            Field::number("runner-timeout", "max_timeout_secs", (1, 600, 1), "秒", ""),
        ),
        Row::new(
            "排队超时",
            Field::number("runner-queue", "queue_timeout_secs", (1, 600, 1), "秒", ""),
        ),
        Row::new(
            "输出上限",
            Field::scaled(
                "runner-output",
                "max_output_bytes",
                (1, 65_536, 1),
                "KB",
                "",
                1024,
            ),
        ),
        Row::new(
            "源码上限",
            Field::scaled(
                "runner-source",
                "max_source_bytes",
                (1, 65_536, 1),
                "KB",
                "",
                1024,
            ),
        ),
        Row::new(
            "任务记录保留",
            Field::number(
                "runner-ttl",
                "task_ttl_secs",
                (10, 86_400, 60),
                "秒",
                "运行结束后保留输出供页面读取的时长。",
            ),
        ),
        Row::new(
            "语言白名单",
            Field::mono(
                "runner-langs",
                "languages",
                "逗号分隔，留空表示全部注册语言可用。",
                "python, node, rust",
                "text",
            ),
        ),
    ]
}

pub(super) fn rate_limit() -> Vec<Row> {
    let mut rows = [
        (
            "登录与注册",
            "rl-strict-rate",
            "strict_per_sec",
            "rl-strict-burst",
            "strict_burst",
        ),
        (
            "图片上传",
            "rl-upload-rate",
            "upload_per_sec",
            "rl-upload-burst",
            "upload_burst",
        ),
        (
            "图片访问",
            "rl-image-rate",
            "image_per_sec",
            "rl-image-burst",
            "image_burst",
        ),
        (
            "发表评论",
            "rl-comment-rate",
            "comment_per_sec",
            "rl-comment-burst",
            "comment_burst",
        ),
        (
            "评论传图",
            "rl-comment-upload-rate",
            "comment_upload_per_sec",
            "rl-comment-upload-burst",
            "comment_upload_burst",
        ),
        (
            "运行代码",
            "rl-code-exec-rate",
            "code_exec_per_sec",
            "rl-code-exec-burst",
            "code_exec_burst",
        ),
        (
            "无法识别 IP",
            "rl-unknown-rate",
            "unknown_per_sec",
            "rl-unknown-burst",
            "unknown_burst",
        ),
        (
            "MCP 请求",
            "rl-mcp-rate",
            "mcp_per_sec",
            "rl-mcp-burst",
            "mcp_burst",
        ),
        (
            "MCP 传图",
            "rl-mcp-upload-rate",
            "mcp_upload_per_sec",
            "rl-mcp-upload-burst",
            "mcp_upload_burst",
        ),
    ]
    .into_iter()
    .map(|(label, rate_id, rate, burst_id, burst)| Row {
        label,
        fields: vec![
            Field::number(rate_id, rate, (1, 10_000, 1), "次/秒", ""),
            Field::number(burst_id, burst, (1, 10_000, 1), "突发", ""),
        ],
    })
    .collect::<Vec<_>>();
    rows.extend([
        Row::new(
            "评论传图日限额",
            Field::number(
                "rl-comment-upload-daily",
                "comment_upload_daily",
                (1, 100_000, 1),
                "次/天",
                "评论区允许匿名传图，日限额是防止磁盘被占满的关键防线。",
            ),
        ),
        Row::new(
            "运行代码日限额",
            Field::number(
                "rl-code-exec-daily",
                "code_exec_daily",
                (1, 100_000, 1),
                "次/天",
                "",
            ),
        ),
        Row::new(
            "回收间隔",
            Field::number(
                "rl-gc",
                "gc_interval_secs",
                (10, 86_400, 60),
                "秒",
                "定期清掉不活跃 IP 的限流桶，释放内存。",
            ),
        ),
    ]);
    rows
}
