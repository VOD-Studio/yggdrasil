//! 原生 Axum JSON 端点。迁移期间沿用现有浏览器的 POST 与响应协议。

use std::future::Future;

use axum::extract::Request;
use axum::http::header::{ACCEPT, REFERER};
use axum::response::Response;
use axum::{routing::post, Router};
use leptos::server_fn::{
    codec::{FromReq, IntoRes, Json},
    error::{FromServerFnError, ServerFnUrlError},
    response::Res,
};
use serde::{de::DeserializeOwned, Serialize};

use crate::api::error::ApiError;

// 参数结构名也是旧 JSON 解码错误的一部分。这里保留请求形状，业务函数不持有传输状态。
macro_rules! post_endpoints {
    ($($endpoint:literal => $args:ident { $($field:ident: $ty:ty),* } => $handler:path),* $(,)?) => {{
        $(
            #[derive(serde::Deserialize)]
            struct $args { $($field: $ty),* }
        )*
        Router::new()
        $(
            .route(concat!("/api/", $endpoint), post(|request| {
                legacy_json(concat!("/api/", $endpoint), request, |$args { $($field),* }| {
                    $handler($($field),*)
                })
            }))
        )*
    }};
}

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    use crate::api::{changelog, friends, posts, settings, writing_guide};
    use crate::pages::components_showcase;

    post_endpoints! {
        "get_site_settings" => GetSiteSettings {} => settings::get_site_settings,
        "get_site_card" => GetSiteCard {} => settings::get_site_card,
        "list_friend_links" => ListFriendLinks {} => friends::list_friend_links,
        "list_archive_posts" => ListArchivePosts { page: i32 } => posts::list_archive_posts,
        "posts_per_year" => PostsPerYear {} => posts::posts_per_year,
        "list_tags" => ListTags {} => posts::list_tags,
        "get_changelog" => GetChangelog {} => changelog::get_changelog,
        "latest_release" => LatestRelease {} => changelog::latest_release,
        "get_writing_guide" => GetWritingGuide {} => writing_guide::get_writing_guide,
        "get_showcase_data" => GetShowcaseData {} => components_showcase::get_showcase_data,
    }
}

/// 旧页面调用原 URL。使用相同的编解码与表单回跳，处理器直接运行在 Axum 中。
async fn legacy_json<Args, Output, Fut>(
    path: &'static str,
    request: Request,
    handler: impl FnOnce(Args) -> Fut,
) -> Response
where
    Args: DeserializeOwned,
    Output: Serialize + Send,
    Fut: Future<Output = Result<Output, ApiError>>,
{
    let headers = request.headers();
    let mut form_target = headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .filter(|accept| accept.contains("text/html"))
        .map(|_| {
            headers
                .get(REFERER)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("/")
                .to_owned()
        });
    let result = async {
        let args = <Args as FromReq<Json, Request, ApiError>>::from_req(request).await?;
        IntoRes::<Json, Response, ApiError>::into_res(handler(args).await?).await
    }
    .await;
    let mut response = match result {
        Ok(response) => {
            if let Some(target) = form_target.as_mut() {
                ServerFnUrlError::<ApiError>::strip_error_info(target);
            }
            response
        }
        Err(error) => {
            let mut response = Response::error_response(path, error.ser());
            response.content_type("application/json");
            if let Some(target) = form_target.as_mut() {
                if let Ok(encoded) = ServerFnUrlError::new(path, error).to_url(target) {
                    *target = encoded.into();
                }
            }
            response
        }
    };
    if let Some(target) = form_target {
        response.redirect(&target);
    }
    response
}
