//! 更新日志页面模块。
//!
//! 对应路由 `/changelog`（`SsrMode::Async`：增强脚本声明位于 `<Suspense>` 内，InOrder 流式
//! 输出开始后无法再写入 `<head>`，直达访问会丢失 `yggdrasil-enhance.js`）。
//!
//! 数据获取：`LazyRoute::data` 创建 `Resource` 调用 `get_changelog` server function，
//! 取回编译期内嵌 CHANGELOG.md 的**结构化解析结果**（版本 → 分类 → 条目 HTML）。
//! 内容随二进制版本固定，只受 SSR 页面缓存 TTL 约束，无需任何主动失效。
//!
//! # 布局
//! 左侧 200px 版本目录卡片（独立滚动、两端渐隐、滑动胶囊标出当前版本、阅读位置），
//! 小屏改为横向版本条；右侧按版本分节，每节按新增 / 改进 / 修复等分组。
//! 不展示 `## [Unreleased]`：部署即发版，解析结果里没有这一节。
//! 目录的阅读跟随由 yggdrasil-core 的 `__initChangelogNav` 维护。

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::{lazy_route, LazyRoute};

use crate::api::changelog::{get_changelog, ChangeGroup, ChangelogData, VersionEntry};
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::skeletons::changelog_skeleton::ChangelogSkeleton;
use crate::components::skeletons::delayed_skeleton::DelayedSkeleton;
use crate::components::ui::{Icon, IconName, StatusBadge};
use crate::hooks::ssr_resource::{prefetch_route_data, route_data, unit, PageJson, RouteData};
use crate::pages::not_found::{NotFound, PageLoadFailed};
use crate::routes::Route;
use crate::utils::error::is_not_found;

/// 更新日志路由，对应 `/changelog`。
pub struct ChangelogRoute {
    changelog: RouteData<ChangelogData>,
}

#[leptos::lazy]
async fn fetch_changelog() -> PageJson<ChangelogData> {
    PageJson::with_hydration(get_changelog().await, hydration_form)
}

/// 正文已由 SSR 写入 `inner_html`。水合只需区分导语有无，并保留高亮和公式样式。
fn hydration_form(data: &ChangelogData) -> ChangelogData {
    fn fragment(html: &str) -> String {
        let mut placeholder = String::new();
        if !html.is_empty() {
            placeholder.push(' ');
            MarkdownStyles::for_html(html).append_markers(&mut placeholder);
        }
        placeholder
    }

    let versions = data
        .versions
        .iter()
        .map(|v| VersionEntry {
            version: v.version.clone(),
            date: v.date.clone(),
            is_latest: v.is_latest,
            intro_html: fragment(&v.intro_html),
            groups: v
                .groups
                .iter()
                .map(|group| ChangeGroup {
                    category: group.category,
                    items_html: fragment(&group.items_html),
                })
                .collect(),
        })
        .collect();
    ChangelogData { versions }
}

#[lazy_route]
impl LazyRoute for ChangelogRoute {
    fn data() -> Self {
        Self {
            changelog: route_data(|| (), unit(fetch_changelog)),
        }
    }

    fn view(this: Self) -> AnyView {
        let changelog = this.changelog;
        view! {
            <Suspense fallback=|| {
                view! {
                    <DelayedSkeleton>
                        <ChangelogSkeleton/>
                    </DelayedSkeleton>
                }
            }>
                {move || Suspend::new(async move {
                    match changelog.await {
                        Ok(ChangelogData { versions }) => {
                            view! { <Changelog versions=versions/> }.into_any()
                        }
                        Err(err) if is_not_found(&err) => view! { <NotFound/> }.into_any(),
                        Err(_) => view! { <PageLoadFailed/> }.into_any(),
                    }
                })}
            </Suspense>
        }
        .into_any()
    }
}

impl ChangelogRoute {
    /// 悬停预取：与 `data()` 相同的取数函数与 source。
    pub fn prefetch_data() {
        prefetch_route_data((), unit(fetch_changelog));
    }
}

#[component]
fn Changelog(versions: Vec<VersionEntry>) -> impl IntoView {
    let styles = versions
        .iter()
        .flat_map(|version| {
            std::iter::once(&version.intro_html)
                .chain(version.groups.iter().map(|group| &group.items_html))
        })
        .fold(MarkdownStyles::default(), |mut styles, html| {
            styles.include(MarkdownStyles::for_html(html));
            styles
        })
        .links();
    let total = versions.len();
    // 最早一个有日期的版本：「2026.06 起」。
    let since = versions
        .iter()
        .rev()
        .find_map(|v| v.date.as_deref())
        .map(month_label);

    let nav = (versions.len() > 1).then(|| view! { <VersionNav versions=versions.clone()/> });
    let cards = versions
        .into_iter()
        .map(|version| view! { <VersionCard version=version/> })
        .collect_view();

    view! {
        <Title text="更新日志 · Yggdrasil"/>
        {styles}
        <div class="changelog">
            <ChangelogHeader total=total since=since/>
            <div class="changelog-layout">
                {nav} <div class="changelog-releases">{cards}</div>
            </div>
        </div>
    }
}

/// 「2026-06-02」→「2026.06」。
fn month_label(date: &str) -> String {
    date.get(..7).unwrap_or(date).replace('-', ".")
}

/// 「2026-10-20」→「2026.10.20」。
fn date_label(date: &str) -> String {
    date.replace('-', ".")
}

/// 页头：返回关于、标题、说明与版本数。骨架屏复用，数据到达前后不跳动。
///
/// `total` / `since` 缺省时不渲染版本数行（骨架屏）；可传值、`Option` 或信号。
#[component]
pub fn ChangelogHeader(
    #[prop(optional, into)] total: MaybeProp<usize>,
    #[prop(optional, into)] since: MaybeProp<String>,
) -> impl IntoView {
    view! {
        <a class="changelog-back page-back" href=Route::About.to_string()>
            <Icon name=IconName::ArrowLeft size=14/>
            "关于"
        </a>
        <header class="changelog-header page-enter">
            <div>
                <h1 class="changelog-title page-title">"更新日志"</h1>
                <p class="changelog-intro">"每个版本新增、改进和修复了什么。"</p>
            </div>
            {move || {
                total
                    .get()
                    .map(|total| {
                        view! {
                            <p class="changelog-count tabular-nums">
                                {format!("{total} 个版本")}
                                {move || since.get().map(|since| format!(" · {since} 起"))}
                            </p>
                        }
                    })
            }}
        </header>
    }
}

/// 有界版本目录：桌面纵向滚动，小屏横向滚动。
/// 浏览器增强负责阅读位置、滑动指示器和目录自身滚动，卸载时清理监听。
#[component]
fn VersionNav(versions: Vec<VersionEntry>) -> impl IntoView {
    #[cfg(target_arch = "wasm32")]
    {
        Effect::new(move |_| {
            crate::bridges::globals::init_changelog_nav();
        });
        on_cleanup(move || {
            crate::bridges::globals::dispose_changelog_nav();
        });
    }

    let count = versions.len();
    let progress = 1.0 / count as f64;
    let items = versions
        .iter()
        .enumerate()
        .map(|(index, v)| {
            view! {
                <VersionNavItem
                    version=v.version.clone()
                    date=v.date.as_deref().map(|d| d.get(5..).unwrap_or(d).replace('-', "."))
                    active=index == 0
                />
            }
        })
        .collect_view();

    view! {
        // P5 §8.2：changelog 导航增强在 yggdrasil-enhance.js，按需注入。SSR 直达烤进
        // head 带 defer，先于 hydration；SPA 首跳由增强调用队列兜底。
        <crate::components::enhance_assets::EnhanceScript/>
        <nav class="changelog-nav" aria-label="版本目录">
            <div class="changelog-nav-panel" style=format!("--nav-progress: {progress}")>
                <div class="changelog-nav-head">
                    <span>"版本"</span>
                    <span class="tabular-nums" data-nav-position="">
                        {format!("01 / {count:02}")}
                    </span>
                </div>
                <div class="changelog-nav-scroll" tabindex="0" aria-label="滚动浏览所有版本">
                    <div class="changelog-nav-items">
                        <div class="changelog-nav-indicator" aria-hidden="true"></div>
                        {items}
                    </div>
                </div>
                <div class="changelog-nav-progress" aria-hidden="true">
                    <span></span>
                </div>
            </div>
        </nav>
    }
}

/// 原生锚点链接，SSR 和未水合时也能导航。
#[component]
fn VersionNavItem(version: String, date: Option<String>, active: bool) -> impl IntoView {
    let href = format!("#v{version}");
    view! {
        <a
            href=href
            class="changelog-nav-link"
            aria-current=active.then_some("location")
        >
            <span class="changelog-nav-label">{version}</span>
            {date.map(|date| view! { <span class="changelog-nav-date tabular-nums">{date}</span> })}
        </a>
    }
}

/// 一个版本：等宽版本号、日期与「最新」，intro（如有），再按分类分组列出条目。
#[component]
fn VersionCard(version: VersionEntry) -> impl IntoView {
    let VersionEntry {
        version: ver,
        date,
        is_latest,
        intro_html,
        groups,
    } = version;

    let date = date.map(|d| {
        view! {
            <time class="changelog-version-date tabular-nums" datetime=d.clone()>
                {date_label(&d)}
            </time>
        }
    });
    let latest = is_latest.then(|| view! { <StatusBadge color_class="badge-clay" label="最新"/> });
    let intro = (!intro_html.is_empty())
        .then(|| view! { <div class="changelog-intro-html" inner_html=intro_html></div> });
    let groups = groups
        .into_iter()
        .map(|group| view! { <ChangeGroupView group=group/> })
        .collect_view();

    view! {
        <section id=format!("v{ver}") class="changelog-version" aria-labelledby=format!("v{ver}-title")>
            <div class="changelog-version-head">
                <h2 id=format!("v{ver}-title") class="changelog-version-title">
                    {ver.clone()}
                </h2>
                {date} {latest}
            </div>
            {intro} {groups}
        </section>
    }
}

/// 单个分类组：分类小标签与条目列表。新增用陶土底，其余为中性灰。
#[component]
fn ChangeGroupView(group: ChangeGroup) -> impl IntoView {
    let ChangeGroup {
        category,
        items_html,
    } = group;

    view! {
        <div class="changelog-group">
            <h3 class="changelog-category" data-category=category.css_class()>
                {category.label()}
            </h3>
            <div class="changelog-items" inner_html=items_html></div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hydration_keeps_intro_branches_and_markdown_styles() {
        use crate::api::changelog::ChangeCategory;

        let data = ChangelogData {
            versions: ["", "普通导语", r#"<span class="katex">公式</span>"#]
                .into_iter()
                .enumerate()
                .map(|(i, intro)| VersionEntry {
                    version: i.to_string(),
                    date: None,
                    is_latest: i == 0,
                    intro_html: intro.into(),
                    groups: vec![ChangeGroup {
                        category: ChangeCategory::Added,
                        items_html: "<pre><code>代码</code></pre>".into(),
                    }],
                })
                .collect(),
        };
        let slim = hydration_form(&data);
        assert_eq!(slim.versions.len(), data.versions.len());
        for (before, after) in data.versions.iter().zip(slim.versions) {
            assert_eq!(after.intro_html.is_empty(), before.intro_html.is_empty());
            assert!(!after.intro_html.contains("导语") && !after.intro_html.contains("公式"));
            assert_eq!(
                MarkdownStyles::for_html(&after.intro_html).katex,
                MarkdownStyles::for_html(&before.intro_html).katex
            );
            let items = &after.groups[0].items_html;
            assert!(!items.contains("代码"));
            assert!(MarkdownStyles::for_html(items).highlight);
        }
    }

    #[test]
    fn dates_use_dots() {
        assert_eq!(month_label("2026-06-02"), "2026.06");
        assert_eq!(date_label("2026-10-20"), "2026.10.20");
    }
}
