//! Axum 页面渲染。

mod about;
mod admin;
mod archives;
mod article;
mod article_comments;
mod auth;
mod changelog;
mod friends;
mod home;
pub(crate) mod not_found;
mod note_reader;
mod notebook;
mod notes_stream;
mod public;
mod search;
mod showcase;
mod writing_guide;

use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::Router;

use crate::static_assets;

pub(crate) const DOCUMENT_ROUTES: &str =
    "/ /about /about/components /about/components/* /about/writing /admin /admin/assets /admin/comments /admin/comments/* /admin/friends /admin/logs /admin/mcp /admin/notebooks /admin/notes /admin/notes/new /admin/notes/edit/* /admin/posts /admin/posts/trash /admin/preview/* /admin/profile /admin/runner /admin/settings /admin/system /admin/write /admin/write/* /archives /changelog /friends /login /notes /notes/* /notes/book/* /page/* /post/* /register /search /tags /tags/*";
pub(crate) const DOCUMENT_TRANSITION_STYLE: &str =
    "@media (prefers-reduced-motion:no-preference){@view-transition{navigation:auto}}";

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    use axum::routing::get;

    auth::routes()
        .merge(admin::routes())
        .route("/about", get(about::page))
        .route("/about/components", get(showcase::gallery))
        .route("/about/components/{slug}", get(showcase::detail))
        .route("/about/writing", get(writing_guide::page))
        .route("/changelog", get(changelog::page))
        .merge(archives::routes())
        .merge(friends::routes())
        .merge(home::routes())
        .merge(article::routes())
        .merge(note_reader::routes())
        .merge(notebook::routes())
        .merge(notes_stream::routes())
        .merge(search::routes())
}

struct Document<'a> {
    title: &'a str,
    route: &'a str,
    css: String,
    theme_script: &'static str,
    navigation_script: &'static str,
    transition_style: &'static str,
}

impl<'a> Document<'a> {
    fn new(title: &'a str, route: &'a str) -> Self {
        Self {
            title,
            route,
            css: static_assets::url(static_assets::STYLE_CSS),
            theme_script: crate::theme::THEME_PRELOAD_SCRIPT,
            navigation_script: include_str!("../../libs/yggdrasil-core/src/early-navigation.js"),
            transition_style: DOCUMENT_TRANSITION_STYLE,
        }
    }
}

fn render(template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            tracing::error!("页面模板渲染失败：{error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
