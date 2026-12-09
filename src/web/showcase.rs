//! 组件图鉴。文案由图鉴清单提供，演示使用独立的固定样例。

mod snippets;

use std::{collections::HashMap, sync::LazyLock};

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::{Deserialize, Serialize, Serializer};

use crate::api::error::ApiError;
use crate::api::settings;
use crate::models::share::ShareContext;
use crate::static_assets;

use super::article::Runnable;
use super::public::PublicShell;
use super::{render, Document};
use snippets::{
    alert_box_preset_message, alert_box_snippet, checkbox_snippet, highlight_snippet, CodeToken,
};

const SECTIONS: [(&str, &str); 4] = [
    ("preview", "预览"),
    ("props", "属性"),
    ("keys", "键盘"),
    ("usage", "用法"),
];
const MASONRY: &str =
    include_str!("../../libs/yggdrasil-core/src/pages/showcase/showcase-preload.js");

#[derive(Deserialize, Serialize)]
pub(crate) struct Catalogue {
    groups: Vec<[String; 2]>,
    components: Vec<Component>,
}

#[derive(Deserialize, Serialize)]
struct Component {
    name: String,
    slug: String,
    label: String,
    group: String,
    summary: String,
    states: String,
    description: String,
    props: Vec<[String; 4]>,
    keys: Vec<[String; 2]>,
    source: String,
    code: String,
    preview_mode: String,
    #[serde(serialize_with = "serialize_legacy_usage_kind")]
    usage_kind: String,
}

// 图鉴清单的序列化只用于旧 RPC，v1.5.2 将用法类型解码成固定枚举。
fn serialize_legacy_usage_kind<S: Serializer>(
    kind: &str,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(if kind == "html" { "browser" } else { kind })
}

#[derive(Deserialize)]
struct Preview {
    card: String,
    detail: String,
    variants: Vec<[String; 2]>,
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    serde_json::from_str(include_str!("showcase/data.json")).expect("组件图鉴清单必须是有效 JSON")
});
static PREVIEWS: LazyLock<HashMap<String, Preview>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("showcase/fixtures.json"))
        .expect("组件图鉴演示必须是有效 JSON")
});

static CARDS: LazyLock<Vec<Card<'static>>> = LazyLock::new(|| {
    CATALOGUE
        .components
        .iter()
        .map(|spec| Card {
            spec,
            html: &PREVIEWS[&spec.slug].card,
            variants: &PREVIEWS[&spec.slug].variants,
            search: format!("{}\n{}\n{}", spec.name, spec.label, spec.summary).to_lowercase(),
            code: highlight_snippet(&spec.code),
        })
        .collect()
});

pub(crate) async fn get_showcase_data() -> Result<&'static Catalogue, ApiError> {
    Ok(&CATALOGUE)
}

struct Card<'a> {
    spec: &'a Component,
    html: &'a str,
    variants: &'a [[String; 2]],
    search: String,
    code: Vec<CodeToken<'a>>,
}

struct Head {
    script: String,
    admin_css: String,
    highlight: String,
    versions: String,
}

impl Head {
    fn new() -> Self {
        Self {
            script: static_assets::url(static_assets::SHOWCASE_JS),
            admin_css: static_assets::url(static_assets::ADMIN_CSS),
            highlight: static_assets::url(static_assets::HIGHLIGHT_CSS),
            versions: static_assets::versions_json(),
        }
    }
}

pub(super) async fn gallery(
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let path = uri
        .path_and_query()
        .map_or(uri.path(), |value| value.as_str());
    let doc = Document::new("组件图鉴 · Yggdrasil", path);
    let shell = shell(&doc, share).await;
    let groups = CATALOGUE
        .groups
        .iter()
        .map(|[slug, label]| {
            let (name, count) = if slug == "all" {
                ("全部", CARDS.len())
            } else {
                (
                    label.as_str(),
                    CARDS.iter().filter(|card| card.spec.group == *slug).count(),
                )
            };
            (slug.as_str(), name, count)
        })
        .collect();
    render(&Gallery {
        doc,
        shell,
        head: Head::new(),
        groups,
        cards: &CARDS,
        interactive: CARDS
            .iter()
            .filter(|card| card.spec.preview_mode == "interactive")
            .count(),
        masonry: MASONRY,
        runner: runner(3100),
    })
}

pub(super) async fn detail(
    Path(slug): Path<String>,
    OriginalUri(uri): OriginalUri,
    share: Option<Extension<ShareContext>>,
) -> Response {
    let path = uri
        .path_and_query()
        .map_or(uri.path(), |value| value.as_str());
    let Some((index, card)) = CARDS
        .iter()
        .enumerate()
        .find(|(_, card)| card.spec.slug == slug)
    else {
        let doc = Document::new("组件未找到 · Yggdrasil", path);
        let shell = shell(&doc, share).await;
        return (
            StatusCode::NOT_FOUND,
            render(&Missing {
                doc,
                shell,
                admin_css: static_assets::url(static_assets::ADMIN_CSS),
            }),
        )
            .into_response();
    };
    let spec = card.spec;
    let title = format!("{} {} · 组件图鉴 · Yggdrasil", spec.label, spec.name);
    let doc = Document::new(&title, path);
    let shell = shell(&doc, share).await;
    let snippet = match slug.as_str() {
        "checkbox" => checkbox_snippet(false, false),
        "alert-box" => alert_box_snippet("success", alert_box_preset_message("success")),
        _ => spec.code.clone(),
    };
    render(&Detail {
        doc,
        shell,
        head: Head::new(),
        spec,
        previous: index.checked_sub(1).map(|previous| CARDS[previous].spec),
        next: CARDS.get(index + 1).map(|card| card.spec),
        group: CATALOGUE
            .groups
            .iter()
            .find(|[id, _]| id == &spec.group)
            .map_or("全部组件", |[_, label]| label.as_str()),
        preview: &PREVIEWS[&spec.slug].detail,
        variants: &PREVIEWS[&spec.slug].variants,
        sections: SECTIONS
            .into_iter()
            .filter(|(key, _)| *key != "keys" || !spec.keys.is_empty())
            .collect(),
        code: highlight_snippet(&snippet),
        runner: runner(3101),
        usage: match spec.usage_kind.as_str() {
            "api" => "Rust 接口",
            "router" => "路由配置",
            "browser" => "TypeScript",
            "html" => "HTML",
            _ => "组件示例",
        },
    })
}

async fn shell(doc: &Document<'_>, share: Option<Extension<ShareContext>>) -> PublicShell {
    let github = settings::get_site_settings()
        .await
        .map(|value| value.github_url)
        .unwrap_or_default();
    PublicShell::new(
        doc,
        share.map(|Extension(value)| value).unwrap_or_default(),
        github,
    )
}

#[derive(Template)]
#[template(path = "pages/showcase/showcase_gallery.html")]
struct Gallery<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    head: Head,
    groups: Vec<(&'a str, &'a str, usize)>,
    cards: &'a [Card<'a>],
    interactive: usize,
    masonry: &'static str,
    runner: String,
}

#[derive(Template)]
#[template(path = "pages/showcase/showcase_detail.html")]
struct Detail<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    head: Head,
    spec: &'a Component,
    group: &'a str,
    preview: &'a str,
    variants: &'a [[String; 2]],
    previous: Option<&'a Component>,
    next: Option<&'a Component>,
    sections: Vec<(&'a str, &'a str)>,
    code: Vec<CodeToken<'a>>,
    usage: &'static str,
    runner: String,
}

#[derive(Template)]
#[template(path = "pages/showcase/showcase_missing.html")]
struct Missing<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    admin_css: String,
}

fn runner(index: usize) -> String {
    Runnable::new(index, "python", "print('让想法生根')\n", None, "")
        .render()
        .expect("本地运行器样例可以渲染")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn catalogue_has_one_complete_preview_per_entry() {
        let groups: HashSet<_> = CATALOGUE.groups.iter().map(|[id, _]| id.as_str()).collect();
        let mut slugs = HashSet::new();
        for entry in &CATALOGUE.components {
            assert!(
                slugs.insert(entry.slug.as_str()),
                "重复组件：{}",
                entry.slug
            );
            assert!(
                groups.contains(entry.group.as_str()),
                "缺少分组：{}",
                entry.group
            );
            assert!(!entry.code.is_empty(), "缺少使用示例：{}", entry.slug);
            let preview = &PREVIEWS[&entry.slug];
            let mut variants = HashSet::new();
            for [name, _] in &preview.variants {
                assert!(variants.insert(name), "重复的 {} 状态：{name}", entry.slug);
            }
            let markup = [&preview.card, &preview.detail]
                .into_iter()
                .chain(preview.variants.iter().map(|[_, html]| html));
            for html in markup {
                assert!(!html.is_empty(), "缺少预览：{}", entry.slug);
                assert!(!html.contains("<script"), "预览含有脚本：{}", entry.slug);
                assert!(
                    !html.contains("<iframe"),
                    "预览含有内嵌文档：{}",
                    entry.slug
                );
            }
        }
        assert_eq!(slugs.len(), PREVIEWS.len());
    }
}
