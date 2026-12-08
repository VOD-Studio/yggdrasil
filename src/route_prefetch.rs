//! 链接悬停预取：把站内地址映射到路由，提前下载目标页面的 WASM 分包。
//!
//! JS 协调器（`libs/yggdrasil-core/src/route-transitions.ts`）在鼠标停留、键盘聚焦或触屏
//! 按下站内链接时，把“路径 + 查询”（无前缀、无哈希）交给 [`prefetch`]。

#[cfg(feature = "server")]
use crate::routes::{AdminPage, RouteTarget};

/// 直开该页面时水合要加载的路由视图分包名：`Lazy::<XxxRoute>` 的视图函数在分包清单里
/// 叫 `__xxx_route_view_<哈希>`，这里给出其中的 `xxx`（后台页面先是外壳，再是子页面）。
/// SSR 据此只为当前路由预载分包，见 `app::HydrationScriptsWithPreload`；漏改只会少预载。
#[cfg(feature = "server")]
pub fn route_view_names(target: &RouteTarget) -> &'static [&'static str] {
    match target {
        RouteTarget::Home { .. } => &["home"],
        RouteTarget::Notes => &["notes"],
        RouteTarget::Notebook { .. } => &["notebook"],
        RouteTarget::Note { .. } => &["note"],
        RouteTarget::Archives => &["archives"],
        RouteTarget::Tag { .. } => &["tag"],
        RouteTarget::Post { .. } => &["post"],
        RouteTarget::Search => &["search"],
        RouteTarget::About => &["about"],
        RouteTarget::WritingGuide => &["writing_guide"],
        RouteTarget::Showcase => &["showcase"],
        RouteTarget::ShowcaseDetail => &["showcase_detail"],
        RouteTarget::Friends => &["friends"],
        RouteTarget::Changelog => &["changelog"],
        RouteTarget::Login => &["login"],
        RouteTarget::Register => &["register"],
        RouteTarget::Admin(page) => match page {
            AdminPage::Dashboard => &["admin_shell", "dashboard"],
            AdminPage::Write => &["admin_shell", "write"],
            AdminPage::WriteEdit => &["admin_shell", "write_edit"],
            AdminPage::Preview => &["admin_shell", "preview"],
            AdminPage::Posts => &["admin_shell", "posts"],
            AdminPage::PostsTrash => &["admin_shell", "posts_trash"],
            AdminPage::Notes => &["admin_shell", "admin_notes"],
            AdminPage::NewNote => &["admin_shell", "new_note"],
            AdminPage::EditNote => &["admin_shell", "edit_note"],
            AdminPage::Notebooks => &["admin_shell", "notebooks"],
            AdminPage::Assets => &["admin_shell", "assets"],
            AdminPage::Friends => &["admin_shell", "friends_admin"],
            AdminPage::Comments => &["admin_shell", "admin_comments"],
            AdminPage::System => &["admin_shell", "system"],
            AdminPage::Runner => &["admin_shell", "runner"],
            AdminPage::Mcp => &["admin_shell", "mcp"],
            AdminPage::Logs => &["admin_shell", "logs"],
            AdminPage::Settings => &["admin_shell", "settings"],
            AdminPage::Profile => &["admin_shell", "profile"],
        },
    }
}

/// 预取目标路由：总是预取视图分包；`with_data` 时再预取页面数据。
/// `is_admin` 为假时跳过 `/admin*`：访客悬停后台链接不下载后台分包。
pub fn prefetch(route: &str, with_data: bool, is_admin: bool) {
    #[cfg(target_arch = "wasm32")]
    if let Some(target) = crate::routes::match_route(route) {
        wasm::preload(&target, is_admin);
        if with_data {
            wasm::prefetch_data(target);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (route, with_data, is_admin);
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use crate::pages::about::AboutRoute;
    use crate::pages::admin::assets::AssetsRoute;
    use crate::pages::admin::comments::AdminCommentsRoute;
    use crate::pages::admin::dashboard::DashboardRoute;
    use crate::pages::admin::friends::FriendsAdminRoute;
    use crate::pages::admin::logs::LogsRoute;
    use crate::pages::admin::mcp::McpRoute;
    use crate::pages::admin::note_editor::{EditNoteRoute, NewNoteRoute};
    use crate::pages::admin::notes::notebooks::NotebooksRoute;
    use crate::pages::admin::notes::AdminNotesRoute;
    use crate::pages::admin::posts::PostsRoute;
    use crate::pages::admin::posts_trash::PostsTrashRoute;
    use crate::pages::admin::preview::PreviewRoute;
    use crate::pages::admin::profile::ProfileRoute;
    use crate::pages::admin::runner::RunnerRoute;
    use crate::pages::admin::settings::SettingsRoute;
    use crate::pages::admin::system::SystemRoute;
    use crate::pages::admin::write::{WriteEditRoute, WriteRoute};
    use crate::pages::admin::AdminShellRoute;
    use crate::pages::archives::ArchivesRoute;
    use crate::pages::changelog::ChangelogRoute;
    use crate::pages::components_showcase::{ShowcaseDetailRoute, ShowcaseRoute};
    use crate::pages::friends::FriendsRoute;
    use crate::pages::home::HomeRoute;
    use crate::pages::login::LoginRoute;
    use crate::pages::notes::{NoteRoute, NotebookRoute, NotesRoute};
    use crate::pages::post_detail::PostRoute;
    use crate::pages::register::RegisterRoute;
    use crate::pages::search::SearchRoute;
    use crate::pages::tags::TagRoute;
    use crate::pages::writing_guide::WritingGuideRoute;
    use crate::routes::{AdminPage, RouteTarget};
    use leptos::task::spawn_local;
    use leptos_router::LazyRoute;

    /// 预取视图分包。`preload()` 失败不缓存，下次悬停或点击仍会重试。
    pub(super) fn preload(target: &RouteTarget, is_admin: bool) {
        match target {
            RouteTarget::Home { .. } => spawn_local(HomeRoute::preload()),
            RouteTarget::Notes => spawn_local(NotesRoute::preload()),
            RouteTarget::Notebook { .. } => spawn_local(NotebookRoute::preload()),
            RouteTarget::Note { .. } => spawn_local(NoteRoute::preload()),
            RouteTarget::Archives => spawn_local(ArchivesRoute::preload()),
            RouteTarget::Tag { .. } => spawn_local(TagRoute::preload()),
            RouteTarget::Post { .. } => spawn_local(PostRoute::preload()),
            RouteTarget::Search => spawn_local(SearchRoute::preload()),
            RouteTarget::About => spawn_local(AboutRoute::preload()),
            RouteTarget::WritingGuide => spawn_local(WritingGuideRoute::preload()),
            RouteTarget::Showcase => spawn_local(ShowcaseRoute::preload()),
            RouteTarget::ShowcaseDetail => spawn_local(ShowcaseDetailRoute::preload()),
            RouteTarget::Friends => spawn_local(FriendsRoute::preload()),
            RouteTarget::Changelog => spawn_local(ChangelogRoute::preload()),
            RouteTarget::Login => spawn_local(LoginRoute::preload()),
            RouteTarget::Register => spawn_local(RegisterRoute::preload()),
            RouteTarget::Admin(page) if is_admin => {
                spawn_local(AdminShellRoute::preload());
                match page {
                    AdminPage::Dashboard => spawn_local(DashboardRoute::preload()),
                    AdminPage::Write => spawn_local(WriteRoute::preload()),
                    AdminPage::WriteEdit => spawn_local(WriteEditRoute::preload()),
                    AdminPage::Preview => spawn_local(PreviewRoute::preload()),
                    AdminPage::Posts => spawn_local(PostsRoute::preload()),
                    AdminPage::PostsTrash => spawn_local(PostsTrashRoute::preload()),
                    AdminPage::Notes => spawn_local(AdminNotesRoute::preload()),
                    AdminPage::NewNote => spawn_local(NewNoteRoute::preload()),
                    AdminPage::EditNote => spawn_local(EditNoteRoute::preload()),
                    AdminPage::Notebooks => spawn_local(NotebooksRoute::preload()),
                    AdminPage::Assets => spawn_local(AssetsRoute::preload()),
                    AdminPage::Friends => spawn_local(FriendsAdminRoute::preload()),
                    AdminPage::Comments => spawn_local(AdminCommentsRoute::preload()),
                    AdminPage::System => spawn_local(SystemRoute::preload()),
                    AdminPage::Runner => spawn_local(RunnerRoute::preload()),
                    AdminPage::Mcp => spawn_local(McpRoute::preload()),
                    AdminPage::Logs => spawn_local(LogsRoute::preload()),
                    AdminPage::Settings => spawn_local(SettingsRoute::preload()),
                    AdminPage::Profile => spawn_local(ProfileRoute::preload()),
                }
            }
            RouteTarget::Admin(_) => {}
        }
    }

    /// 预取页面数据。不预取：`Search`（无路由数据）、`Showcase*`（客户端已有缓存）、
    /// `Login`/`Register`、全部 `Admin(..)`（后台数据依赖会话且常被写操作改动）。
    pub(super) fn prefetch_data(target: RouteTarget) {
        match target {
            RouteTarget::Home { page } => HomeRoute::prefetch_data(page.as_deref()),
            RouteTarget::Notes => NotesRoute::prefetch_data(),
            RouteTarget::Notebook { id } => NotebookRoute::prefetch_data(&id),
            RouteTarget::Note { slug, book } => NoteRoute::prefetch_data(slug, book.as_deref()),
            RouteTarget::Archives => ArchivesRoute::prefetch_data(),
            RouteTarget::Tag { tag } => TagRoute::prefetch_data(tag),
            RouteTarget::Post { slug } => PostRoute::prefetch_data(slug),
            RouteTarget::About => AboutRoute::prefetch_data(),
            RouteTarget::Friends => FriendsRoute::prefetch_data(),
            RouteTarget::Changelog => ChangelogRoute::prefetch_data(),
            RouteTarget::WritingGuide => WritingGuideRoute::prefetch_data(),
            RouteTarget::Search
            | RouteTarget::Showcase
            | RouteTarget::ShowcaseDetail
            | RouteTarget::Login
            | RouteTarget::Register
            | RouteTarget::Admin(_) => {}
        }
    }
}
