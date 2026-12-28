//! 写作指南的正文、接入配置与页面模板。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::api::settings;
use crate::api::writing_guide::{get_writing_guide, SKILL_URL};
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::ui::IconName;
use crate::models::share::ShareContext;
use crate::ssr_cache::SsrBypassed;
use crate::static_assets;

use super::public::PublicShell;
use super::{render, spliced, Document};

/// 客户端：名称、配置文件位置与官方文档。顺序与 `WritingGuideData::configs` 一致。
const CLIENTS: [(&str, &str, &str); 3] = [
    (
        "Codex",
        "~/.codex/config.toml",
        "https://developers.openai.com/codex/mcp",
    ),
    (
        "OMP",
        "~/.omp/agent/mcp.json",
        "https://github.com/can1357/oh-my-pi/blob/main/docs/mcp-config.md",
    ),
    (
        "OpenCode",
        "~/.config/opencode/opencode.json",
        "https://opencode.ai/docs/mcp-servers/",
    ),
];

/// 正文支持的功能：标题、说明与最小写法。
const FEATURES: [(&str, &str, &str); 4] = [
    (
        "可运行代码",
        "围栏语言名后加 runnable，阅读页提供运行按钮。",
        "```python runnable\nprint(sum([2, 4, 6]))\n```",
    ),
    (
        "Mermaid 图表",
        "流程图、时序图与关系图以代码形式书写，跟随明暗主题。",
        "```mermaid\nflowchart LR\n  草稿 --> 审阅 --> 发布\n```",
    ),
    (
        "数学与化学公式",
        "行内与独立公式使用 KaTeX 排版，化学式使用 \\ce{}。",
        "$$E = mc^2$$\n\n$\\ce{2H2 + O2 -> 2H2O}$",
    ),
    (
        "脚注、表格与折叠",
        "支持脚注、表格、任务列表与折叠内容。",
        "适用条件见脚注[^note]。\n\n[^note]: 输入在计算期间不变。",
    ),
];

pub(super) async fn page(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
    bypass: Option<Extension<SsrBypassed>>,
) -> Response {
    let path = uri.path();
    let route = uri.path_and_query().map_or(path, |value| value.as_str());
    let share = share.map(|Extension(share)| share).unwrap_or_default();
    let bypass = bypass.map(|Extension(value)| value);
    if let Some(response) = spliced::try_serve(path, route, &share, bypass) {
        return response;
    }
    let generation = crate::ssr_cache::current_generation(path);
    let (guide, settings) = tokio::join!(get_writing_guide(), settings::get_site_settings());
    let github_url = settings.map(|value| value.github_url).unwrap_or_default();
    let Ok(guide) = guide else {
        let doc = Document::new("写作指南 · Yggdrasil", route);
        let shell = PublicShell::new(&doc, share, github_url);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            render(&WritingFailure { doc, shell }),
        )
            .into_response();
    };
    let styles = MarkdownStyles::for_html(guide.html);
    let clients = CLIENTS.map(|(name, path, url)| Client { name, path, url });
    spliced::render_and_store(
        path,
        route,
        share.clone(),
        generation,
        bypass,
        |render_route| {
            let doc = Document::new("写作指南 · Yggdrasil", render_route);
            let shell = PublicShell::new(&doc, share.clone(), github_url.clone());
            WritingPage {
                doc,
                shell,
                writing_css: static_assets::url(static_assets::WRITING_GUIDE_CSS),
                script: static_assets::url(static_assets::WRITING_JS),
                highlight: styles
                    .highlight
                    .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
                katex: styles
                    .katex
                    .then(|| static_assets::url(static_assets::KATEX_CSS)),
                install_prompt: &guide.install_prompt,
                configs: &guide.configs,
                initial: &clients[0],
                clients: &clients,
                features: &FEATURES,
                html: guide.html,
                toc: guide.toc_html,
                skill_url: SKILL_URL,
                back: IconName::ArrowLeft,
                download: IconName::Download,
                copy: IconName::Copy,
                check: IconName::Check,
                external: IconName::ArrowUpRight,
            }
            .render()
        },
    )
}

struct Client {
    name: &'static str,
    path: &'static str,
    url: &'static str,
}

#[derive(Template)]
#[template(path = "pages/about/writing_guide.html")]
struct WritingPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    writing_css: String,
    script: String,
    highlight: Option<String>,
    katex: Option<String>,
    install_prompt: &'a str,
    configs: &'a [String; 3],
    initial: &'a Client,
    clients: &'a [Client; 3],
    features: &'a [(&'static str, &'static str, &'static str)],
    html: &'static str,
    toc: &'static str,
    skill_url: &'static str,
    back: IconName,
    download: IconName,
    copy: IconName,
    check: IconName,
    external: IconName,
}

#[derive(Template)]
#[template(path = "pages/errors/page_load_failure.html")]
struct WritingFailure<'a> {
    doc: Document<'a>,
    shell: PublicShell,
}
