//! 后台导航、面包屑与首屏侧栏状态。

use crate::api::admin_stats::AdminNavCounts;
use crate::components::ui::{Crumb, IconName};
use crate::routes::Route;

/// 首屏恢复侧栏宽度与折叠状态，避免 交互初始化前侧栏跳一下。外壳挂载后改由
/// 根元素的 `data-sidebar` 与 `--admin-sidebar-w` 决定。
pub(crate) const SIDEBAR_PRELOAD_SCRIPT: &str = r#"
(function() {
    try {
        var html = document.documentElement;
        var width = parseFloat(localStorage.getItem('yggdrasil-admin-sidebar-width'));
        if (width >= 200 && width <= 320) html.style.setProperty('--admin-sidebar-w', width + 'px');
        if (localStorage.getItem('yggdrasil-admin-sidebar-collapsed') === 'true') {
            html.setAttribute('data-admin-sidebar', 'collapsed');
        }
    } catch (e) {}
})();
"#;

/// 后台页面种类：由 `/admin` 下的路径字符串分类，替代原先对 `Route` 枚举的匹配。
///
/// 用于侧栏激活项、面包屑、页面标题和布局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminPage {
    /// 仪表盘（`/admin`）。
    Dashboard,
    /// 文章管理。
    Posts,
    /// 文章回收站。
    PostsTrash,
    /// 写文章。
    Write,
    /// 编辑文章。
    WriteEdit,
    /// 文章预览。
    PostPreview,
    /// 笔记管理。
    AdminNotes,
    /// 新建笔记。
    NewNote,
    /// 编辑笔记。
    EditNote,
    /// 笔记本管理。
    AdminNotebooks,
    /// 素材管理。
    Assets,
    /// 友链管理。
    FriendsAdmin,
    /// 评论管理（含分页）。
    AdminComments,
    /// 系统状态。
    System,
    /// 代码运行器。
    Runner,
    /// MCP 接入。
    Mcp,
    /// 运行日志。
    Logs,
    /// 站点设置。
    Settings,
    /// 个人资料。
    Profile,
    /// 其余路径（未匹配的后台地址）。
    Other,
}

impl AdminPage {
    /// 按路径（不含查询串）分类；末尾斜杠忽略。
    pub fn from_path(path: &str) -> Self {
        let path = path.trim_end_matches('/');
        let Some(rest) = path.strip_prefix("/admin") else {
            return AdminPage::Other;
        };
        let mut segments = rest.split('/').skip(1);
        let first = segments.next();
        let second = segments.next();
        let third = segments.next();
        match (first, second, third, segments.next()) {
            (None, ..) if rest.is_empty() => AdminPage::Dashboard,
            (Some("write"), None, ..) => AdminPage::Write,
            (Some("write"), Some(_), None, _) => AdminPage::WriteEdit,
            (Some("preview"), Some(_), None, _) => AdminPage::PostPreview,
            (Some("posts"), None, ..) => AdminPage::Posts,
            (Some("posts"), Some("trash"), None, _) => AdminPage::PostsTrash,
            (Some("notes"), None, ..) => AdminPage::AdminNotes,
            (Some("notes"), Some("new"), None, _) => AdminPage::NewNote,
            (Some("notes"), Some("edit"), Some(_), None) => AdminPage::EditNote,
            (Some("notebooks"), None, ..) => AdminPage::AdminNotebooks,
            (Some("assets"), None, ..) => AdminPage::Assets,
            (Some("friends"), None, ..) => AdminPage::FriendsAdmin,
            (Some("comments"), None, ..) => AdminPage::AdminComments,
            (Some("comments"), Some(_), None, _) => AdminPage::AdminComments,
            (Some("system"), None, ..) => AdminPage::System,
            (Some("runner"), None, ..) => AdminPage::Runner,
            (Some("mcp"), None, ..) => AdminPage::Mcp,
            (Some("logs"), None, ..) => AdminPage::Logs,
            (Some("settings"), None, ..) => AdminPage::Settings,
            (Some("profile"), None, ..) => AdminPage::Profile,
            _ => AdminPage::Other,
        }
    }

    /// 写文章与笔记编辑器自带页头。
    pub(crate) fn is_write(self) -> bool {
        matches!(
            self,
            AdminPage::Write | AdminPage::WriteEdit | AdminPage::NewNote | AdminPage::EditNote
        )
    }

    /// 写作、设置和日志页面在主内容区内部自行滚动。
    pub(crate) fn scrolls_internally(self) -> bool {
        self.is_write() || matches!(self, AdminPage::Settings | AdminPage::Logs)
    }
}

/// 侧栏中的一个栏目。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdminSection {
    Dashboard,
    Posts,
    Notes,
    Assets,
    Comments,
    Friends,
    Mcp,
    Settings,
    System,
    Logs,
    Runner,
}

/// 侧栏分组：分组名与其中的栏目。
pub(crate) const NAV_GROUPS: [(Option<&str>, &[AdminSection]); 4] = [
    (None, &[AdminSection::Dashboard]),
    (
        Some("内容"),
        &[
            AdminSection::Posts,
            AdminSection::Notes,
            AdminSection::Assets,
            AdminSection::Comments,
        ],
    ),
    (
        Some("站点"),
        &[
            AdminSection::Friends,
            AdminSection::Mcp,
            AdminSection::Settings,
        ],
    ),
    (
        Some("系统"),
        &[
            AdminSection::System,
            AdminSection::Logs,
            AdminSection::Runner,
        ],
    ),
];

impl AdminSection {
    pub(crate) fn nav_item(self) -> (&'static str, IconName, Route) {
        match self {
            Self::Dashboard => ("仪表盘", IconName::LayoutDashboard, Route::Admin),
            Self::Posts => ("文章", IconName::FileText, Route::Posts),
            Self::Notes => ("笔记", IconName::NotebookPen, Route::AdminNotes),
            Self::Assets => ("素材", IconName::Image, Route::Assets),
            Self::Comments => ("评论", IconName::MessageSquare, Route::AdminComments),
            Self::Friends => ("友链", IconName::Link, Route::FriendsAdmin),
            Self::Mcp => ("MCP 接入", IconName::Plug, Route::Mcp),
            Self::Settings => ("设置", IconName::SlidersHorizontal, Route::SiteSettingsPage),
            Self::System => ("系统状态", IconName::Activity, Route::System),
            Self::Logs => ("日志", IconName::List, Route::Logs),
            Self::Runner => ("代码运行器", IconName::Terminal, Route::Runner),
        }
    }

    /// 页面所属栏目：写作、回收站与预览归「文章」，笔记本与笔记编辑归「笔记」。
    /// 个人资料不在侧栏栏目里，由底部用户行标示。
    pub(crate) fn of(page: AdminPage) -> Option<Self> {
        Some(match page {
            AdminPage::Dashboard => AdminSection::Dashboard,
            AdminPage::Posts
            | AdminPage::PostsTrash
            | AdminPage::Write
            | AdminPage::WriteEdit
            | AdminPage::PostPreview => AdminSection::Posts,
            AdminPage::AdminNotes
            | AdminPage::AdminNotebooks
            | AdminPage::NewNote
            | AdminPage::EditNote => AdminSection::Notes,
            AdminPage::Assets => AdminSection::Assets,
            AdminPage::AdminComments => AdminSection::Comments,
            AdminPage::FriendsAdmin => AdminSection::Friends,
            AdminPage::Mcp => AdminSection::Mcp,
            AdminPage::Settings => AdminSection::Settings,
            AdminPage::System => AdminSection::System,
            AdminPage::Logs => AdminSection::Logs,
            AdminPage::Runner => AdminSection::Runner,
            AdminPage::Profile | AdminPage::Other => return None,
        })
    }

    fn group(self) -> &'static str {
        NAV_GROUPS
            .iter()
            .find(|(_, items)| items.contains(&self))
            .and_then(|(group, _)| *group)
            .unwrap_or("")
    }
}

/// 顶栏面包屑与手机顶栏标题。子页面以所属栏目为上一级（可点击），栏目页以分组名
/// 为上一级。
pub(crate) fn admin_crumbs(page: AdminPage) -> (Vec<Crumb>, &'static str) {
    let sub = |section: AdminSection, title: &'static str| {
        let (label, _, route) = section.nav_item();
        (
            vec![Crumb::link(label, route), Crumb::current(title)],
            title,
        )
    };
    match page {
        AdminPage::Dashboard => (vec![Crumb::current("概览")], "仪表盘"),
        AdminPage::PostsTrash => sub(AdminSection::Posts, "回收站"),
        AdminPage::Write => sub(AdminSection::Posts, "写文章"),
        AdminPage::WriteEdit => sub(AdminSection::Posts, "编辑文章"),
        AdminPage::PostPreview => sub(AdminSection::Posts, "预览"),
        AdminPage::AdminNotebooks => sub(AdminSection::Notes, "笔记本"),
        AdminPage::NewNote => sub(AdminSection::Notes, "新建笔记"),
        AdminPage::EditNote => sub(AdminSection::Notes, "编辑笔记"),
        AdminPage::Profile => (
            vec![Crumb::text("账户"), Crumb::current("个人资料")],
            "个人资料",
        ),
        other => match AdminSection::of(other) {
            Some(section) => {
                let (label, _, _) = section.nav_item();
                (
                    vec![Crumb::text(section.group()), Crumb::current(label)],
                    label,
                )
            }
            None => (vec![Crumb::current("后台")], "后台"),
        },
    }
}

/// 侧栏数量文字：评论有待审时显示待审数（陶土强调），否则显示总数。
pub(crate) fn nav_count(
    section: AdminSection,
    counts: Option<AdminNavCounts>,
) -> Option<(String, bool)> {
    let counts = counts?;
    match section {
        AdminSection::Posts => Some((counts.posts.to_string(), false)),
        AdminSection::Assets => Some((counts.assets.to_string(), false)),
        AdminSection::Comments if counts.pending_comments > 0 => {
            Some((format!("{} 待审", counts.pending_comments), true))
        }
        AdminSection::Comments => Some((counts.comments.to_string(), false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_from_path_matches_every_admin_route() {
        let cases = [
            (Route::Admin, AdminPage::Dashboard),
            (Route::Write, AdminPage::Write),
            (Route::WriteEdit { id: 7 }, AdminPage::WriteEdit),
            (
                Route::PostPreview {
                    slug: "a b".to_string(),
                },
                AdminPage::PostPreview,
            ),
            (Route::Posts, AdminPage::Posts),
            (Route::PostsTrash, AdminPage::PostsTrash),
            (Route::AdminNotes, AdminPage::AdminNotes),
            (Route::NewNote, AdminPage::NewNote),
            (Route::EditNote { id: 3 }, AdminPage::EditNote),
            (Route::AdminNotebooks, AdminPage::AdminNotebooks),
            (Route::Assets, AdminPage::Assets),
            (Route::FriendsAdmin, AdminPage::FriendsAdmin),
            (Route::AdminComments, AdminPage::AdminComments),
            (
                Route::AdminCommentsPage { page: 2 },
                AdminPage::AdminComments,
            ),
            (Route::System, AdminPage::System),
            (Route::Runner, AdminPage::Runner),
            (Route::Mcp, AdminPage::Mcp),
            (Route::Logs, AdminPage::Logs),
            (Route::SiteSettingsPage, AdminPage::Settings),
            (Route::Profile, AdminPage::Profile),
        ];
        for (route, expected) in cases {
            assert_eq!(
                AdminPage::from_path(&route.to_string()),
                expected,
                "{route}"
            );
        }
        // 末尾斜杠与未知路径。
        assert_eq!(AdminPage::from_path("/admin/"), AdminPage::Dashboard);
        assert_eq!(AdminPage::from_path("/admin/posts/"), AdminPage::Posts);
        assert_eq!(AdminPage::from_path("/admin/nope"), AdminPage::Other);
        assert_eq!(AdminPage::from_path("/admin/posts/1/2"), AdminPage::Other);
        assert_eq!(AdminPage::from_path("/administrator"), AdminPage::Other);
        assert_eq!(AdminPage::from_path("/login"), AdminPage::Other);
    }

    #[test]
    fn scroll_and_write_flags_follow_page() {
        assert!(AdminPage::Write.is_write());
        assert!(AdminPage::EditNote.is_write());
        assert!(!AdminPage::Posts.is_write());
        assert!(AdminPage::Settings.scrolls_internally());
        assert!(AdminPage::Logs.scrolls_internally());
        assert!(AdminPage::NewNote.scrolls_internally());
        assert!(!AdminPage::Dashboard.scrolls_internally());
    }

    #[test]
    fn subpages_belong_to_their_section() {
        assert_eq!(
            AdminSection::of(AdminPage::PostsTrash),
            Some(AdminSection::Posts)
        );
        assert_eq!(
            AdminSection::of(AdminPage::EditNote),
            Some(AdminSection::Notes)
        );
        assert_eq!(AdminSection::of(AdminPage::Profile), None);
        let (crumbs, title) = admin_crumbs(AdminPage::AdminNotebooks);
        assert_eq!(title, "笔记本");
        assert_eq!(crumbs[0].to, Some(Route::AdminNotes.to_string()));
        let (crumbs, title) = admin_crumbs(AdminPage::Logs);
        assert_eq!(title, "日志");
        assert_eq!(crumbs[0].label, "系统");
        assert_eq!(crumbs[0].to, None);
        let (crumbs, title) = admin_crumbs(AdminPage::Other);
        assert_eq!(title, "后台");
        assert_eq!(crumbs.len(), 1);
    }

    #[test]
    fn comment_count_prefers_pending() {
        let mut counts = AdminNavCounts {
            posts: 41,
            assets: 37,
            comments: 8,
            pending_comments: 0,
        };
        assert_eq!(
            nav_count(AdminSection::Comments, Some(counts)),
            Some(("8".to_string(), false))
        );
        counts.pending_comments = 2;
        assert_eq!(
            nav_count(AdminSection::Comments, Some(counts)),
            Some(("2 待审".to_string(), true))
        );
        assert_eq!(nav_count(AdminSection::Notes, Some(counts)), None);
        assert_eq!(nav_count(AdminSection::Posts, None), None);
    }
}
