//! 固定路径静态资源的内容版本号。
//!
//! 全局样式、启动脚本和按需加载的浏览器库放在 `public/` 下，文件名固定。页面引用它们时带
//! `?v=<内容摘要>`：内容一变地址就变。EdgeOne 的缓存键包含查询参数，所以浏览器和 CDN
//! 节点都能长期缓存，见 `middleware::cache_control_for_path`。只有版本号与当前文件一致时
//! 才返回 immutable；滚动发布期间旧页面带旧版本号来请求，拿到的新内容仍须每次校验，
//! 不会以旧地址被长期缓存。
//!
//! 服务端按文件内容计算摘要，按修改时间和长度缓存。`make dev-assets` 改了文件，下一次
//! 渲染就会换新版本号。版本表经 `shell` 里的 `<script type="application/json">`
//! （id 为 [`VERSIONS_ELEMENT_ID`]）下发给浏览器：Rust 端用 [`url`] 读取，libs 用
//! `@yggdrasil/shared` 的 `assetUrl` 读取。文件不存在时（未构建 libs 的测试或开发环境）
//! 返回不带版本号的地址，缓存策略也退回 no-cache。

/// 站点样式（Bun 构建产物）。
pub const STYLE_CSS: &str = "/style.css";
/// 后台与组件图鉴样式（Bun 构建产物，入口 input-admin.css）。
pub const ADMIN_CSS: &str = "/admin.css";
/// 后台样式 `<link>` 的 id：SSR 写入与客户端补插共用，避免重复插入。
pub const ADMIN_CSS_ELEMENT_ID: &str = "ygg-admin-css";
/// 代码高亮样式。
pub const HIGHLIGHT_CSS: &str = "/highlight.css";
/// KaTeX 样式。
pub const KATEX_CSS: &str = "/katex/katex.min.css";
/// yggdrasil-core 启动脚本（导航协调器、主题、浏览器库加载器）。
pub const CORE_JS: &str = "/yggdrasil-core/yggdrasil-core.js";
/// 正文增强脚本（mermaid、目录、changelog、瀑布流）。
pub const ENHANCE_JS: &str = "/yggdrasil-core/yggdrasil-enhance.js";
/// 登录与注册页的表单交互。
pub const AUTH_JS: &str = "/yggdrasil-core/yggdrasil-auth.js";
/// 原生公共页面的外壳。
pub const PUBLIC_JS: &str = "/yggdrasil-core/yggdrasil-public.js";
/// 全站搜索面板，首次打开时加载。
pub const PALETTE_JS: &str = "/yggdrasil-core/yggdrasil-palette.js";
/// 更新日志版本目录。
pub const CHANGELOG_JS: &str = "/yggdrasil-core/yggdrasil-changelog.js";
/// 写作指南的配置切换、复制和展开。
pub const WRITING_JS: &str = "/yggdrasil-core/yggdrasil-writing.js";
/// 友链头像、复制与列表重试。
pub const FRIENDS_JS: &str = "/yggdrasil-core/yggdrasil-friends.js";
/// 归档与标签详情的展开、分页和重试。
pub const ARCHIVES_JS: &str = "/yggdrasil-core/yggdrasil-archives.js";
/// 首页的搜索提交、历史位置和文章区重试。
pub const HOME_JS: &str = "/yggdrasil-core/yggdrasil-home.js";
/// 全文搜索的输入与结果交互。
pub const SEARCH_PAGE_JS: &str = "/yggdrasil-core/yggdrasil-search-page.js";
/// 阅读页评论和历史位置。
pub const ARTICLE_JS: &str = "/yggdrasil-core/yggdrasil-article.js";
/// 阅读页中的可运行代码块。
pub const ARTICLE_RUNNER_JS: &str = "/yggdrasil-core/yggdrasil-article-runner.js";
/// 笔记本目录的分页与原地重试。
pub const NOTEBOOK_JS: &str = "/yggdrasil-core/yggdrasil-notebook.js";
/// 阅读页站长一侧的编辑入口。
pub const NOTE_READER_JS: &str = "/yggdrasil-core/yggdrasil-note-reader.js";
/// 笔记就地编辑器，由编辑入口在需要时加载。
pub const NOTE_INLINE_EDITOR_JS: &str = "/yggdrasil-core/yggdrasil-note-inline-editor.js";
/// 笔记流的类型、标签、查询和加载更多。
pub const NOTES_STREAM_JS: &str = "/yggdrasil-core/yggdrasil-notes-stream.js";
/// 笔记流的站长发布与原地编辑入口。
pub const NOTES_STREAM_OWNER_JS: &str = "/yggdrasil-core/yggdrasil-notes-stream-owner.js";
/// 后台外壳、抽屉和导航。
pub const ADMIN_SHELL_JS: &str = "/yggdrasil-core/yggdrasil-admin-shell.js";
/// 后台命令面板，打开时加载。
pub const ADMIN_PALETTE_JS: &str = "/yggdrasil-core/yggdrasil-admin-palette.js";
/// 仪表盘柱图、浏览器时区和原地重试。
pub const DASHBOARD_JS: &str = "/yggdrasil-core/yggdrasil-dashboard.js";
/// 友链后台表单与排序。
pub const ADMIN_FRIENDS_JS: &str = "/yggdrasil-core/yggdrasil-admin-friends.js";
/// 后台单选素材窗口，打开后才下载。
pub const ASSET_PICKER_JS: &str = "/yggdrasil-core/yggdrasil-asset-picker.js";
/// 换页时仍未收到友链提交结果，才读取反馈。
pub const FRIEND_WRITE_FEEDBACK_JS: &str = "/yggdrasil-core/yggdrasil-friend-write-feedback.js";
/// 后台试运行的语言切换和资源覆盖。
pub const ADMIN_RUNNER_JS: &str = "/yggdrasil-core/yggdrasil-admin-runner.js";
/// 个人资料的保存、上传和密码表单。
pub const ADMIN_PROFILE_JS: &str = "/yggdrasil-core/yggdrasil-admin-profile.js";
/// 日志筛选、历史分页与实时流。
pub const ADMIN_LOGS_JS: &str = "/yggdrasil-core/yggdrasil-admin-logs.js";
/// 文章分页、筛选、行菜单与回收站操作。
pub const ADMIN_POSTS_JS: &str = "/yggdrasil-core/yggdrasil-admin-posts.js";
/// 后台评论筛选、审核与回复。
pub const ADMIN_COMMENTS_JS: &str = "/yggdrasil-core/yggdrasil-admin-comments.js";
/// 后台令牌、权限与客户端配置。
pub const ADMIN_MCP_JS: &str = "/yggdrasil-core/yggdrasil-admin-mcp.js";
/// 文章预览宽度切换与发布。
pub const ADMIN_PREVIEW_JS: &str = "/yggdrasil-core/yggdrasil-admin-preview.js";
pub const ADMIN_WRITE_JS: &str = "/yggdrasil-core/yggdrasil-admin-write.js";
pub const ADMIN_NOTES_JS: &str = "/yggdrasil-core/yggdrasil-admin-notes.js";
pub const ADMIN_NOTE_EDITOR_JS: &str = "/yggdrasil-core/yggdrasil-admin-note-editor.js";
pub const ADMIN_NOTEBOOKS_JS: &str = "/yggdrasil-core/yggdrasil-admin-notebooks.js";
pub const ADMIN_ASSETS_JS: &str = "/yggdrasil-core/yggdrasil-admin-assets.js";
pub const ADMIN_SYSTEM_JS: &str = "/yggdrasil-core/yggdrasil-admin-system.js";
pub const SHOWCASE_JS: &str = "/yggdrasil-core/yggdrasil-showcase.js";
pub const ADMIN_SETTINGS_JS: &str = "/yggdrasil-core/yggdrasil-admin-settings.js";
/// 灯箱脚本。
pub const LIGHTBOX_JS: &str = "/lightbox/lightbox.js";
/// 灯箱样式。
pub const LIGHTBOX_CSS: &str = "/lightbox/lightbox.css";

/// 下发版本表的 `<script type="application/json">` 元素 id，libs 里同名常量须保持一致。
pub const VERSIONS_ELEMENT_ID: &str = "ygg-asset-versions";

/// 参与版本化的全部资源。编辑器和终端由 libs 按需加载，地址写在
/// `libs/yggdrasil-core/src/browser-library.ts`。
pub const ALL: &[&str] = &[
    STYLE_CSS,
    ADMIN_CSS,
    HIGHLIGHT_CSS,
    KATEX_CSS,
    CORE_JS,
    ENHANCE_JS,
    AUTH_JS,
    PUBLIC_JS,
    PALETTE_JS,
    CHANGELOG_JS,
    WRITING_JS,
    FRIENDS_JS,
    ARCHIVES_JS,
    HOME_JS,
    SEARCH_PAGE_JS,
    ARTICLE_JS,
    ARTICLE_RUNNER_JS,
    NOTEBOOK_JS,
    NOTE_READER_JS,
    NOTE_INLINE_EDITOR_JS,
    NOTES_STREAM_JS,
    NOTES_STREAM_OWNER_JS,
    ADMIN_SHELL_JS,
    ADMIN_PALETTE_JS,
    DASHBOARD_JS,
    ADMIN_FRIENDS_JS,
    ASSET_PICKER_JS,
    FRIEND_WRITE_FEEDBACK_JS,
    ADMIN_RUNNER_JS,
    ADMIN_PROFILE_JS,
    ADMIN_LOGS_JS,
    ADMIN_POSTS_JS,
    ADMIN_COMMENTS_JS,
    ADMIN_MCP_JS,
    ADMIN_PREVIEW_JS,
    ADMIN_WRITE_JS,
    ADMIN_NOTES_JS,
    ADMIN_NOTE_EDITOR_JS,
    ADMIN_NOTEBOOKS_JS,
    ADMIN_ASSETS_JS,
    ADMIN_SYSTEM_JS,
    ADMIN_SETTINGS_JS,
    SHOWCASE_JS,
    LIGHTBOX_JS,
    LIGHTBOX_CSS,
    "/tiptap/editor.js",
    "/tiptap/editor.css",
    "/tiptap/comment.js",
    "/tiptap/comment.css",
    "/tiptap/math-renderer.js",
    "/tiptap/code-highlighter.js",
    "/codemirror/editor-module.js",
    "/xterm/terminal.js",
    "/xterm/terminal.css",
];

/// 带版本号的地址；没有版本号（文件缺失）时原样返回。
pub fn url(path: &'static str) -> String {
    match version(path) {
        Some(version) => format!("{path}?v={version}"),
        None => path.to_string(),
    }
}

/// 该路径是否需要后台样式：后台 `/admin…` 与组件图鉴 `/about/components…`。
#[cfg(feature = "server")]
pub fn needs_admin_css(path: &str) -> bool {
    crate::routes::is_admin_path(path) || crate::routes::is_showcase_path(path)
}

/// 客户端导航进入需要后台样式的路由时补插 `<link>`：已存在（SSR 写入或之前插过）就不动，
/// 离开后也不移除。由这些路由的 `LazyRoute::data()` 调用，样式与视图分包并行下载。
pub fn ensure_admin_css() {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        if document.get_element_by_id(ADMIN_CSS_ELEMENT_ID).is_some() {
            return;
        }
        let (Ok(link), Ok(Some(head))) = (
            document.create_element("link"),
            document.query_selector("head"),
        ) else {
            return;
        };
        let _ = link.set_attribute("id", ADMIN_CSS_ELEMENT_ID);
        let _ = link.set_attribute("rel", "stylesheet");
        let _ = link.set_attribute("href", &url(ADMIN_CSS));
        let _ = head.append_child(&link);
    }
}

#[cfg(feature = "server")]
pub use server::{is_current, versions_json};

#[cfg(feature = "server")]
use server::version;

#[cfg(feature = "server")]
mod server {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex, PoisonError};
    use std::time::SystemTime;

    use sha2::Digest;

    use super::ALL;

    struct Hashed {
        modified: SystemTime,
        len: u64,
        version: String,
    }

    static CACHE: LazyLock<Mutex<HashMap<&'static str, Hashed>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    /// 当前文件内容的版本号：SHA-256 前 8 字节的十六进制。不在 [`ALL`] 里或文件不存在时为 None。
    pub(super) fn version(path: &str) -> Option<String> {
        let path = *ALL.iter().find(|known| **known == path)?;
        let file = crate::startup::site_root().join(path.trim_start_matches('/'));
        let meta = std::fs::metadata(&file).ok()?;
        let (modified, len) = (meta.modified().ok()?, meta.len());
        {
            let cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(hashed) = cache.get(path) {
                if hashed.modified == modified && hashed.len == len {
                    return Some(hashed.version.clone());
                }
            }
        }
        let bytes = std::fs::read(&file).ok()?;
        let version = hex::encode(&sha2::Sha256::digest(&bytes)[..8]);
        CACHE.lock().unwrap_or_else(PoisonError::into_inner).insert(
            path,
            Hashed {
                modified,
                len,
                version: version.clone(),
            },
        );
        Some(version)
    }

    /// 请求的 `v` 参数是否等于该资源当前的版本号。
    pub fn is_current(path: &str, query: Option<&str>) -> bool {
        let Some(requested) = query
            .into_iter()
            .flat_map(|query| query.split('&'))
            .find_map(|pair| pair.strip_prefix("v="))
        else {
            return false;
        };
        version(path).is_some_and(|current| current == requested)
    }

    /// 版本表 JSON（`{"/style.css":"…",…}`），只含存在的文件。路径与摘要都不含需转义的字符。
    pub fn versions_json() -> String {
        let entries: Vec<String> = ALL
            .iter()
            .filter_map(|path| version(path).map(|version| format!("\"{path}\":\"{version}\"")))
            .collect();
        format!("{{{}}}", entries.join(","))
    }
}

/// 浏览器端从 SSR 下发的版本表里读取。
#[cfg(not(feature = "server"))]
fn version(path: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let text = web_sys::window()?
            .document()?
            .get_element_by_id(VERSIONS_ELEMENT_ID)?
            .text_content()?;
        let versions = js_sys::JSON::parse(&text).ok()?;
        js_sys::Reflect::get(&versions, &path.into())
            .ok()?
            .as_string()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = path;
        None
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    /// 在临时站点目录里写文件，验证版本号跟随内容变化、只认当前版本。
    #[test]
    #[serial_test::serial]
    fn version_follows_content_and_only_current_is_immutable() {
        let root = std::env::temp_dir().join(format!("ygg-static-assets-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let previous = std::env::var_os("LEPTOS_SITE_ROOT");
        std::env::set_var("LEPTOS_SITE_ROOT", &root);

        assert_eq!(url(HIGHLIGHT_CSS), HIGHLIGHT_CSS, "文件缺失时不带版本号");
        assert!(!is_current(HIGHLIGHT_CSS, Some("v=anything")));

        let file = root.join("highlight.css");
        std::fs::write(&file, "a{}").unwrap();
        let first = url(HIGHLIGHT_CSS);
        let v1 = first.strip_prefix("/highlight.css?v=").unwrap().to_string();
        assert_eq!(v1.len(), 16);
        assert!(is_current(HIGHLIGHT_CSS, Some(&format!("x=1&v={v1}"))));
        assert!(!is_current(HIGHLIGHT_CSS, None));
        assert!(!is_current(HIGHLIGHT_CSS, Some("v=0000000000000000")));
        assert_eq!(versions_json(), format!("{{\"/highlight.css\":\"{v1}\"}}"));

        // 改内容（长度也变）后版本号随之改变，旧版本号不再算当前。
        std::fs::write(&file, "a{color:red}").unwrap();
        let v2 = url(HIGHLIGHT_CSS)
            .strip_prefix("/highlight.css?v=")
            .unwrap()
            .to_string();
        assert_ne!(v1, v2);
        assert!(!is_current(HIGHLIGHT_CSS, Some(&format!("v={v1}"))));

        // 不在清单里的路径一律不版本化，防止借此读取任意文件。
        std::fs::write(root.join("other.css"), "b{}").unwrap();
        assert!(!is_current("/other.css", Some("v=x")));

        match previous {
            Some(value) => std::env::set_var("LEPTOS_SITE_ROOT", value),
            None => std::env::remove_var("LEPTOS_SITE_ROOT"),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn admin_css_only_for_admin_and_showcase_paths() {
        for path in [
            "/admin",
            "/admin/posts",
            "/about/components",
            "/about/components/button",
        ] {
            assert!(needs_admin_css(path), "{path}");
        }
        for path in ["/administrator", "/about", "/about/componentsx", "/"] {
            assert!(!needs_admin_css(path), "{path}");
        }
    }
}
