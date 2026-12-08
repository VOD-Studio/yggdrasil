//! 图鉴链接悬停时提前读取视图分包。

#[cfg(feature = "server")]
pub fn route_view_names(target: &crate::routes::RouteTarget) -> &'static [&'static str] {
    use crate::routes::RouteTarget;
    match target {
        RouteTarget::Showcase => &["showcase"],
        RouteTarget::ShowcaseDetail => &["showcase_detail"],
        _ => &[],
    }
}

pub fn prefetch(_route: &str, _with_data: bool, _is_admin: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        use crate::pages::components_showcase::{ShowcaseDetailRoute, ShowcaseRoute};
        use crate::routes::{match_route, RouteTarget};
        use leptos::task::spawn_local;
        use leptos_router::LazyRoute;

        match match_route(_route) {
            Some(RouteTarget::Showcase) => spawn_local(ShowcaseRoute::preload()),
            Some(RouteTarget::ShowcaseDetail) => spawn_local(ShowcaseDetailRoute::preload()),
            _ => {}
        }
    }
}
