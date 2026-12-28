//! 更新日志正文随二进制固定，首次访问渲染后复用 HTML 片段。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use tokio::sync::OnceCell;

use crate::api::changelog::{changelog_data, VersionEntry};
use crate::api::error::ApiError;
use crate::api::settings;
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::ui::IconName;
use crate::models::share::ShareContext;
use crate::ssr_cache::SsrBypassed;
use crate::static_assets;

use super::public::PublicShell;
use super::{render, spliced, Document};

struct ChangelogHtml {
    content: String,
    has_index: bool,
    styles: MarkdownStyles,
}

static HTML: OnceCell<ChangelogHtml> = OnceCell::const_new();

async fn rendered() -> Result<&'static ChangelogHtml, ApiError> {
    HTML.get_or_try_init(|| async {
        let data = changelog_data().await?;
        tokio::task::spawn_blocking(move || {
            let versions = &data.versions;
            let mut styles = MarkdownStyles::default();
            for version in versions {
                styles.include(MarkdownStyles::for_html(&version.intro_html));
                for group in &version.groups {
                    styles.include(MarkdownStyles::for_html(&group.items_html));
                }
            }
            let count = versions.len();
            let content = ChangelogContent {
                versions,
                since: versions
                    .iter()
                    .rev()
                    .find_map(|version| version.date.as_deref())
                    .map(month_label),
                count,
                progress: 1.0 / count.max(1) as f64,
                position: format!("01 / {count:02}"),
                back: IconName::ArrowLeft,
            }
            .render()
            .map_err(|error| {
                tracing::error!("更新日志模板渲染失败：{error}");
                ApiError::Internal("更新日志渲染失败".into())
            })?;
            Ok(ChangelogHtml {
                content,
                has_index: count > 1,
                styles,
            })
        })
        .await
        .map_err(|_| ApiError::Internal("更新日志渲染任务失败".into()))?
    })
    .await
}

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
    let (data, settings) = tokio::join!(rendered(), settings::get_site_settings());
    let data = data.ok();
    let github_url = settings.map(|value| value.github_url).unwrap_or_default();
    let styles = data.map(|data| data.styles).unwrap_or_default();
    if data.is_some() {
        return spliced::render_and_store(
            path,
            route,
            share.clone(),
            generation,
            bypass,
            |render_route| {
                let doc = Document::new("更新日志 · Yggdrasil", render_route);
                let shell = PublicShell::new(&doc, share.clone(), github_url.clone());
                ChangelogPage {
                    doc,
                    shell,
                    data,
                    changelog_css: static_assets::url(static_assets::CHANGELOG_CSS),
                    highlight: styles
                        .highlight
                        .then(|| static_assets::url(static_assets::HIGHLIGHT_CSS)),
                    katex: styles
                        .katex
                        .then(|| static_assets::url(static_assets::KATEX_CSS)),
                    script: data
                        .filter(|data| data.has_index)
                        .map(|_| static_assets::url(static_assets::CHANGELOG_JS)),
                }
                .render()
            },
        );
    }
    let doc = Document::new("Yggdrasil Blog", route);
    let shell = PublicShell::new(&doc, share, github_url);
    let page = ChangelogPage {
        doc,
        shell,
        data: None,
        changelog_css: static_assets::url(static_assets::CHANGELOG_CSS),
        highlight: None,
        katex: None,
        script: None,
    };
    (StatusCode::INTERNAL_SERVER_ERROR, render(&page)).into_response()
}

#[derive(Template)]
#[template(path = "pages/changelog/changelog.html")]
struct ChangelogPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    data: Option<&'static ChangelogHtml>,
    changelog_css: String,
    highlight: Option<String>,
    katex: Option<String>,
    script: Option<String>,
}

#[derive(Template)]
#[template(
    path = "pages/changelog/changelog_content.html",
    whitespace = "minimize"
)]
struct ChangelogContent<'a> {
    versions: &'a [VersionEntry],
    since: Option<String>,
    count: usize,
    progress: f64,
    position: String,
    back: IconName,
}

impl ChangelogContent<'_> {
    fn day(&self, date: &str) -> String {
        date.get(5..).unwrap_or(date).replace('-', ".")
    }

    fn date(&self, date: &str) -> String {
        date.replace('-', ".")
    }
}

fn month_label(date: &str) -> String {
    date.get(..7).unwrap_or(date).replace('-', ".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_use_dots() {
        assert_eq!(month_label("2026-06-02"), "2026.06");
        let content = ChangelogContent {
            versions: &[],
            since: None,
            count: 0,
            progress: 0.0,
            position: String::new(),
            back: IconName::ArrowLeft,
        };
        assert_eq!(content.day("2026-10-20"), "10.20");
        assert_eq!(content.date("2026-10-20"), "2026.10.20");
    }
}
