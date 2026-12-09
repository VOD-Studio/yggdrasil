//! 原生 404 文档，与旧的服务端推荐规则共用查询。

use askama::Template;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::api::{posts, settings};
use crate::components::{mascot::Mascot, ui::IconName};
use crate::models::share::ShareContext;
use crate::{routes::Route, utils::time};

use super::{public::PublicShell, render, Document};

pub(crate) async fn page(route: &str, share: Option<ShareContext>) -> Response {
    let doc = Document::new("页面不存在 · Yggdrasil", route);
    let (found, settings) = tokio::join!(
        posts::recommend_for_path(route.to_owned()),
        settings::get_site_settings(),
    );
    let shell = PublicShell::new(
        &doc,
        share.unwrap_or_default(),
        settings
            .map(|settings| settings.github_url)
            .unwrap_or_default(),
    );
    let found = found.ok().filter(|found| !found.posts.is_empty());
    let terms = found.as_ref().map(|found| found.words.join("」「"));
    let posts = found
        .into_iter()
        .flat_map(|found| found.posts)
        .map(|post| Recommendation {
            href: Route::PostDetail { slug: post.slug }.to_string(),
            title: post.title,
            date: post.published_at.map(|date| time::ymd(&date, '.')),
        })
        .collect();
    (
        StatusCode::NOT_FOUND,
        render(&NotFoundPage {
            doc,
            shell,
            terms,
            posts,
            panic: Mascot::Panic.src(),
            search: IconName::Search,
        }),
    )
        .into_response()
}

struct Recommendation {
    href: String,
    title: String,
    date: Option<String>,
}

#[derive(Template)]
#[template(path = "pages/errors/not_found.html")]
struct NotFoundPage<'a> {
    doc: Document<'a>,
    shell: PublicShell,
    terms: Option<String>,
    posts: Vec<Recommendation>,
    panic: &'static str,
    search: IconName,
}
