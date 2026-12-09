//! 后台导航、面包屑与首屏侧栏状态。

use crate::api::admin_stats::AdminNavCounts;
use crate::components::ui::{Crumb, IconName};
use crate::routes::Route;

/// 首屏恢复侧栏宽度与折叠状态，避免交互初始化前侧栏跳动。外壳挂载后改由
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

/// 后台处理器选择页面种类，供侧栏、面包屑、页头与布局使用。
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
}

impl AdminPage {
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
            AdminPage::Profile => return None,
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
        other => match AdminSection::of(other) {
            Some(section) => {
                let (label, _, _) = section.nav_item();
                (
                    vec![Crumb::text(section.group()), Crumb::current(label)],
                    label,
                )
            }
            None => (
                vec![Crumb::text("账户"), Crumb::current("个人资料")],
                "个人资料",
            ),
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
        let (crumbs, title) = admin_crumbs(AdminPage::Profile);
        assert_eq!(title, "个人资料");
        assert_eq!(crumbs[0].label, "账户");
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
