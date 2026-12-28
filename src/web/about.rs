//! 关于页，直接利用已缓存的统计并在一次 HTML 响应中输出。

use askama::Template;
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::Extension;

use crate::api::{changelog, posts, settings};
use crate::components::ui::IconName;
use crate::models::post::Tag;
use crate::models::share::ShareContext;
use crate::routes::Route;
use crate::ssr_cache::SsrBypassed;

use super::public::PublicShell;
use super::{spliced, Document};

const TOP_TAGS: usize = 8;
const MAX_YEARS: usize = 8;
const BAR_MAX_PX: f64 = 96.0;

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
    let (years, tags, release, settings) = tokio::join!(
        posts::posts_per_year(),
        posts::list_public_tags(),
        changelog::latest_release(),
        settings::get_site_settings(),
    );
    let github_url = settings.map(|value| value.github_url).unwrap_or_default();
    let years = years.unwrap_or_default();
    let total = years.iter().map(|year| year.count).sum();
    let first = years.first().map(|year| year.year).unwrap_or_default();
    let tags = tags.map(|value| value.tags).unwrap_or_default();
    let (version, date) = release
        .ok()
        .flatten()
        .unwrap_or_else(|| (env!("CARGO_PKG_VERSION").to_owned(), None));
    let release_label = date.map_or_else(|| version.clone(), |date| format!("{version} · {date}"));
    let tags = tag_bars(tags);
    let (years, year_label) = year_bars(&years);
    spliced::render_and_store(
        path,
        route,
        share.clone(),
        generation,
        bypass,
        |render_route| {
            let doc = Document::new("关于 · Yggdrasil", render_route);
            let shell = PublicShell::new(&doc, share.clone(), github_url.clone());
            AboutPage {
                doc,
                shell,
                total,
                first,
                tags,
                years,
                year_label,
                version,
                release_label,
                arrow_icon: IconName::ArrowRight,
                rss_icon: IconName::Rss,
            }
            .render()
        },
    )
}

#[derive(Template)]
#[template(path = "pages/about/about.html")]
struct AboutPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    total: i64,
    first: i32,
    tags: Vec<TagBar>,
    years: Vec<YearBar>,
    year_label: String,
    version: String,
    release_label: String,
    arrow_icon: IconName,
    rss_icon: IconName,
}

struct TagBar {
    name: String,
    count: i64,
    href: Route,
    width: String,
}

fn tag_bars(mut tags: Vec<Tag>) -> Vec<TagBar> {
    tags.truncate(TOP_TAGS);
    let max = tags
        .iter()
        .map(|tag| tag.post_count)
        .max()
        .unwrap_or(1)
        .max(1);
    tags.into_iter()
        .map(|tag| TagBar {
            href: Route::TagDetail {
                tag: tag.name.clone(),
            },
            name: tag.name,
            count: tag.post_count,
            width: format!("{:.1}", bar_percent(tag.post_count, max)),
        })
        .collect()
}

struct YearBar {
    year: i32,
    count: i64,
    class: &'static str,
    height: String,
}

fn year_bars(years: &[posts::YearCount]) -> (Vec<YearBar>, String) {
    let shown = &years[years.len().saturating_sub(MAX_YEARS)..];
    let max = shown
        .iter()
        .map(|year| year.count)
        .max()
        .unwrap_or(1)
        .max(1);
    let last = shown.last().map(|year| year.year);
    let label = shown
        .iter()
        .map(|year| format!("{} 年 {} 篇", year.year, year.count))
        .collect::<Vec<_>>()
        .join("，");
    let bars = shown
        .iter()
        .map(|year| YearBar {
            year: year.year,
            count: year.count,
            class: if Some(year.year) == last {
                "about-year-bar is-current"
            } else if year.count == 0 {
                "about-year-bar is-empty"
            } else {
                "about-year-bar"
            },
            height: format!("{:.0}", bar_height(year.count, max)),
        })
        .collect();
    (bars, label)
}

fn bar_percent(count: i64, max: i64) -> f64 {
    count as f64 / max as f64 * 100.0
}

fn bar_height(count: i64, max: i64) -> f64 {
    (count as f64 / max as f64 * BAR_MAX_PX).max(2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_scale_to_the_largest_value_and_keep_a_baseline() {
        assert_eq!(bar_percent(8, 16), 50.0);
        assert_eq!(bar_height(15, 15), BAR_MAX_PX);
        assert_eq!(bar_height(0, 15), 2.0);
    }
}
