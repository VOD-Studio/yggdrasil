//! 页面地址的匹配与参数解码，供请求规范化与导航使用。

/// 页面路由与已解码的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteTarget {
    /// `/`（`None`）或 `/page/:page`（已解码的页码段）。
    Home {
        page: Option<String>,
    },
    Notes,
    Notebook {
        id: String,
    },
    /// `/notes/:slug`，`book` 来自查询串 `?book=`。
    Note {
        slug: String,
        book: Option<String>,
    },
    Archives,
    Tag {
        tag: String,
    },
    Post {
        slug: String,
    },
    Search,
    About,
    WritingGuide,
    Showcase,
    ShowcaseDetail,
    Friends,
    Changelog,
    Login,
    Register,
    Admin(AdminPage),
}

/// `/admin/*` 子页面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminPage {
    Dashboard,
    Write,
    WriteEdit,
    Preview,
    Posts,
    PostsTrash,
    Notes,
    NewNote,
    EditNote,
    Notebooks,
    Assets,
    Friends,
    Comments,
    System,
    Runner,
    Mcp,
    Logs,
    Settings,
    Profile,
}

/// 以百分号编码解码路径及查询参数。
fn decode_parameter(value: &str) -> String {
    percent_encoding::percent_decode_str(value)
        .decode_utf8_lossy()
        .into_owned()
}

/// 查询串里第一个名为 `key` 的参数值（键、值都解码）。
fn query_value(search: &str, key: &str) -> Option<String> {
    search.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (decode_parameter(k) == key).then(|| decode_parameter(v))
    })
}

/// `route` 为“路径 + 可选查询”（无前缀、无哈希）。不匹配任何页面返回 `None`。
pub fn match_route(route: &str) -> Option<RouteTarget> {
    let (path, search) = route.split_once('?').unwrap_or((route, ""));
    let rest = path.strip_prefix('/')?;
    if rest.is_empty() {
        return Some(RouteTarget::Home { page: None });
    }

    // 最长页面路径是 `/admin/notes/edit/{id}`。空段由地址规范化或 404 处理。
    let mut segments = [""; 4];
    let mut len = 0;
    for segment in rest.split('/') {
        if segment.is_empty() {
            return None;
        }
        *segments.get_mut(len)? = segment;
        len += 1;
    }
    Some(match &segments[..len] {
        ["page", page] => RouteTarget::Home {
            page: Some(decode_parameter(page)),
        },
        ["notes"] => RouteTarget::Notes,
        ["notes", "book", id] => RouteTarget::Notebook {
            id: decode_parameter(id),
        },
        ["notes", slug] => RouteTarget::Note {
            slug: decode_parameter(slug),
            book: query_value(search, "book"),
        },
        ["archives"] => RouteTarget::Archives,
        ["tags", tag] => RouteTarget::Tag {
            tag: decode_parameter(tag),
        },
        ["post", slug] => RouteTarget::Post {
            slug: decode_parameter(slug),
        },
        ["search"] => RouteTarget::Search,
        ["about"] => RouteTarget::About,
        ["about", "writing"] => RouteTarget::WritingGuide,
        ["about", "components"] => RouteTarget::Showcase,
        ["about", "components", _] => RouteTarget::ShowcaseDetail,
        ["friends"] => RouteTarget::Friends,
        ["changelog"] => RouteTarget::Changelog,
        ["login"] => RouteTarget::Login,
        ["register"] => RouteTarget::Register,
        ["admin", rest @ ..] => RouteTarget::Admin(match rest {
            [] => AdminPage::Dashboard,
            ["write"] => AdminPage::Write,
            ["write", _] => AdminPage::WriteEdit,
            ["preview", _] => AdminPage::Preview,
            ["posts"] => AdminPage::Posts,
            ["posts", "trash"] => AdminPage::PostsTrash,
            ["notes"] => AdminPage::Notes,
            ["notes", "new"] => AdminPage::NewNote,
            ["notes", "edit", _] => AdminPage::EditNote,
            ["notebooks"] => AdminPage::Notebooks,
            ["assets"] => AdminPage::Assets,
            ["friends"] => AdminPage::Friends,
            ["comments"] | ["comments", _] => AdminPage::Comments,
            ["system"] => AdminPage::System,
            ["runner"] => AdminPage::Runner,
            ["mcp"] => AdminPage::Mcp,
            ["logs"] => AdminPage::Logs,
            ["settings"] => AdminPage::Settings,
            ["profile"] => AdminPage::Profile,
            _ => return None,
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(slug: &str) -> Option<RouteTarget> {
        Some(RouteTarget::Post { slug: slug.into() })
    }

    #[test]
    fn notebook_needs_three_segments() {
        assert_eq!(
            match_route("/notes/book/3"),
            Some(RouteTarget::Notebook { id: "3".into() })
        );
        assert_eq!(
            match_route("/notes/book"),
            Some(RouteTarget::Note {
                slug: "book".into(),
                book: None
            })
        );
    }

    #[test]
    fn params_are_percent_decoded() {
        assert_eq!(
            match_route("/tags/%E4%B8%AD%E6%96%87"),
            Some(RouteTarget::Tag {
                tag: "中文".into()
            })
        );
        assert_eq!(match_route("/post/a%20b"), post("a b"));
        assert_eq!(match_route("/post/a%2Fb+"), post("a/b+"));
    }

    #[test]
    fn note_takes_the_first_book_query() {
        assert_eq!(
            match_route("/notes/x?book=7&book=8"),
            Some(RouteTarget::Note {
                slug: "x".into(),
                book: Some("7".into())
            })
        );
        assert_eq!(
            match_route("/notes/x?other=1"),
            Some(RouteTarget::Note {
                slug: "x".into(),
                book: None
            })
        );
    }

    #[test]
    fn home_pages() {
        assert_eq!(match_route("/"), Some(RouteTarget::Home { page: None }));
        assert_eq!(
            match_route("/page/2"),
            Some(RouteTarget::Home {
                page: Some("2".into())
            })
        );
    }

    #[test]
    fn admin_pages() {
        use crate::routes::Route;

        for (route, expected) in [
            (Route::Admin, AdminPage::Dashboard),
            (Route::Write, AdminPage::Write),
            (Route::WriteEdit { id: 7 }, AdminPage::WriteEdit),
            (
                Route::PostPreview { slug: "a b".into() },
                AdminPage::Preview,
            ),
            (Route::Posts, AdminPage::Posts),
            (Route::PostsTrash, AdminPage::PostsTrash),
            (Route::AdminNotes, AdminPage::Notes),
            (Route::NewNote, AdminPage::NewNote),
            (Route::EditNote { id: 3 }, AdminPage::EditNote),
            (Route::AdminNotebooks, AdminPage::Notebooks),
            (Route::Assets, AdminPage::Assets),
            (Route::FriendsAdmin, AdminPage::Friends),
            (Route::AdminComments, AdminPage::Comments),
            (Route::AdminCommentsPage { page: 2 }, AdminPage::Comments),
            (Route::System, AdminPage::System),
            (Route::Runner, AdminPage::Runner),
            (Route::Mcp, AdminPage::Mcp),
            (Route::Logs, AdminPage::Logs),
            (Route::SiteSettingsPage, AdminPage::Settings),
            (Route::Profile, AdminPage::Profile),
        ] {
            assert_eq!(
                match_route(&route.to_string()),
                Some(RouteTarget::Admin(expected)),
                "{route}"
            );
        }
        assert_eq!(match_route("/admin/unknown"), None);
    }

    #[test]
    fn unmatched_routes() {
        for route in [
            "/post/",
            "/post",
            "/post/a/b",
            "//",
            "/unknown",
            "/api/x",
            "/admin/notes/edit/9/extra",
            "/admin/notes//edit/9",
            "",
            "post/a",
            "/archives/",
        ] {
            assert_eq!(match_route(route), None, "{route:?}");
        }
    }
}
