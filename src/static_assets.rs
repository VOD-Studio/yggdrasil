//! 固定路径静态资源的内容版本号。
//!
//! 全局样式、启动脚本和按需加载的浏览器库放在 `public/` 下，文件名固定。页面引用它们时带
//! `?v=<内容摘要>`：内容一变地址就变。EdgeOne 的缓存键包含查询参数，所以浏览器和 CDN
//! 节点都能长期缓存，见 `middleware::cache_control_for_path`。只有版本号与当前文件一致时
//! 才返回 immutable；滚动发布期间旧页面带旧版本号来请求，拿到的新内容仍须每次校验，
//! 不会以旧地址被长期缓存。
//!
//! 正式包启动时读取资产清单；开发环境按文件内容计算摘要，按修改时间和长度缓存。`make dev-assets` 改了文件，下一次
//! 渲染就会换新版本号。版本表经 `shell` 里的 `<script type="application/json">`
//! （id 为 [`VERSIONS_ELEMENT_ID`]）下发给浏览器：模板用 [`url`] 输出链接，libs 用
//! `@yggdrasil/shared` 的 `assetUrl` 读取。文件不存在时（未构建 libs 的测试或开发环境）
//! 返回不带版本号的地址，缓存策略也退回 no-cache。

/// 站点样式（Bun 构建产物）。
pub const STYLE_CSS: &str = "/style.css";
/// 后台与组件图鉴样式（Bun 构建产物，入口 input-admin.css）。
pub const ADMIN_CSS: &str = "/admin.css";
/// 公开笔记流、笔记本目录与阅读页样式。
pub const NOTES_CSS: &str = "/notes.css";
/// 可运行代码块样式（仅含可运行代码的公开页按需加载）。
pub const RUNNER_CSS: &str = "/runner.css";
/// 全站搜索面板样式（首次打开搜索面板时加载）。
pub const PALETTE_CSS: &str = "/palette.css";
/// 更新日志页样式。
pub const CHANGELOG_CSS: &str = "/changelog.css";
/// 写作指南页样式。
pub const WRITING_GUIDE_CSS: &str = "/writing-guide.css";
/// 代码高亮样式。
pub const HIGHLIGHT_CSS: &str = "/highlight.css";
/// KaTeX 样式。
pub const KATEX_CSS: &str = "/katex/katex.min.css";
/// 灯箱脚本。
pub const LIGHTBOX_JS: &str = "/lightbox/lightbox.js";
/// 灯箱样式。
pub const LIGHTBOX_CSS: &str = "/lightbox/lightbox.css";
/// 文章评论选择器首次打开时加载的表情包清单。
pub const COMMENT_STICKERS: &str = "/images/stickers/manifest.json";

/// 下发版本表的 `<script type="application/json">` 元素 id，libs 里同名常量须保持一致。
pub const VERSIONS_ELEMENT_ID: &str = "ygg-asset-versions";

macro_rules! page_scripts {
    ($($(#[$doc:meta])* $name:ident => $path:literal,)*) => {
        $($(#[$doc])* pub const $name: &str = $path;)*

        /// 参与版本化的全部资源。编辑器和终端由 libs 按需加载，地址写在
        /// `libs/yggdrasil-core/src/shared/browser-library.ts`。
        pub const ALL: &[&str] = &[
            STYLE_CSS,
            ADMIN_CSS,
            NOTES_CSS,
            RUNNER_CSS,
            PALETTE_CSS,
            CHANGELOG_CSS,
            WRITING_GUIDE_CSS,
            HIGHLIGHT_CSS,
            KATEX_CSS,
            $($name,)*
            LIGHTBOX_JS,
            LIGHTBOX_CSS,
            COMMENT_STICKERS,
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
    };
}

include!(concat!(env!("OUT_DIR"), "/page_scripts.rs"));

pub(crate) fn requested_version(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|pair| pair.strip_prefix("v="))
}

/// 带版本号的地址；没有版本号（文件缺失）时原样返回。
pub fn url(path: &'static str) -> String {
    match version(path) {
        Some(version) => format!("{path}?v={version}"),
        None => path.to_string(),
    }
}

pub use server::{is_current, versions_json};
pub(crate) use server::{load_release, read_previous_versions};

use server::version;

mod server {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
    use std::time::SystemTime;

    use sha2::Digest;

    use super::ALL;

    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Manifest {
        format_version: Option<u32>,
        #[serde(default)]
        assets: Vec<ManifestAsset>,
    }

    impl Manifest {
        fn read(root: &Path) -> Result<Option<Self>, String> {
            match std::fs::read(root.join("release-manifest.json")) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|error| error.to_string()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.to_string()),
            }
        }

        fn assets_by_path(&self) -> HashMap<&str, &ManifestAsset> {
            self.assets
                .iter()
                .map(|entry| (entry.path.as_str(), entry))
                .collect()
        }
    }

    #[derive(Deserialize)]
    struct ManifestAsset {
        path: String,
        sha256: String,
        bytes: u64,
    }

    struct ReleaseAssets {
        versions: HashMap<&'static str, String>,
        json: String,
    }

    static RELEASE: OnceLock<ReleaseAssets> = OnceLock::new();

    /// 从上一发布清单读取允许回退的固定路径及其内容版本。
    pub(crate) fn read_previous_versions(
        root: &Path,
    ) -> Result<Option<HashMap<&'static str, String>>, String> {
        let Some(manifest) = Manifest::read(root)? else {
            return Ok(None);
        };
        if manifest.format_version != Some(2) {
            return Ok(None);
        }
        let entries = manifest.assets_by_path();
        Ok(Some(
            ALL.iter()
                .copied()
                .filter_map(|path| {
                    let hash = entries.get(path)?.sha256.get(..16)?;
                    hash.bytes()
                        .all(|byte| byte.is_ascii_hexdigit())
                        .then(|| (path, hash.to_owned()))
                })
                .collect(),
        ))
    }

    pub(crate) fn load_release(root: &Path) -> Result<(), String> {
        for path in [super::STYLE_CSS, super::ADMIN_CSS, super::PUBLIC_JS] {
            if !root.join(path.trim_start_matches('/')).is_file() {
                return Err(format!("缺少 {path}，开发环境请先运行 make build-assets"));
            }
        }
        let Some(manifest) = Manifest::read(root)? else {
            return Ok(());
        };
        if manifest.format_version != Some(2) {
            return Err("无法识别发布清单版本".into());
        }
        let entries = manifest.assets_by_path();
        let mut versions = HashMap::with_capacity(ALL.len());
        for &path in ALL {
            let entry = entries
                .get(path)
                .ok_or_else(|| format!("发布清单缺少 {path}"))?;
            let metadata = root
                .join(path.trim_start_matches('/'))
                .metadata()
                .map_err(|error| format!("{path}：{error}"))?;
            if !metadata.is_file()
                || metadata.len() != entry.bytes
                || entry.sha256.len() != 64
                || !entry
                    .sha256
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(format!("资源与发布清单不匹配：{path}"));
            }
            versions.insert(path, entry.sha256[..16].to_owned());
        }
        let json = versions_table(|path| versions.get(path).cloned());
        let _ = RELEASE.set(ReleaseAssets { versions, json });
        Ok(())
    }

    struct Hashed {
        modified: SystemTime,
        len: u64,
        version: String,
    }

    static CACHE: LazyLock<Mutex<HashMap<&'static str, Hashed>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    /// 当前文件内容的版本号：SHA-256 前 8 字节的十六进制。不在 [`ALL`] 里或文件不存在时为 None。
    pub(super) fn version(path: &str) -> Option<String> {
        if let Some(release) = RELEASE.get() {
            return release.versions.get(path).cloned();
        }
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
        let Some(requested) = super::requested_version(query) else {
            return false;
        };
        version(path).is_some_and(|current| current == requested)
    }

    /// 版本表 JSON（`{"/style.css":"…",…}`），只含存在的文件。路径与摘要都不含需转义的字符。
    pub fn versions_json() -> String {
        RELEASE
            .get()
            .map_or_else(|| versions_table(version), |release| release.json.clone())
    }

    fn versions_table(get_version: impl Fn(&str) -> Option<String>) -> String {
        let entries: Vec<String> = ALL
            .iter()
            .filter_map(|path| get_version(path).map(|version| format!("\"{path}\":\"{version}\"")))
            .collect();
        format!("{{{}}}", entries.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_manifest_version_has_distinct_startup_and_previous_window_policies() {
        let root = std::env::temp_dir().join(format!("ygg-prev-assets-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        for asset in [STYLE_CSS, ADMIN_CSS, PUBLIC_JS] {
            let path = root.join(asset.trim_start_matches('/'));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        assert!(read_previous_versions(&root).unwrap().is_none());
        load_release(&root).unwrap();

        let asset = serde_json::json!({
            "path": PUBLIC_JS,
            "sha256": "01".repeat(32),
            "bytes": 1,
        });
        let manifest = root.join("release-manifest.json");
        std::fs::write(
            &manifest,
            serde_json::json!({ "assets": [asset] }).to_string(),
        )
        .unwrap();
        assert!(read_previous_versions(&root).unwrap().is_none());
        assert_eq!(load_release(&root).unwrap_err(), "无法识别发布清单版本");

        std::fs::write(
            &manifest,
            serde_json::json!({ "format_version": 2, "assets": [asset] }).to_string(),
        )
        .unwrap();
        let versions = read_previous_versions(&root).unwrap().unwrap();
        assert_eq!(
            versions.get(PUBLIC_JS).map(String::as_str),
            Some("0101010101010101")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 在临时站点目录里写文件，验证版本号跟随内容变化、只认当前版本。
    #[test]
    #[serial_test::serial]
    fn version_follows_content_and_only_current_is_immutable() {
        let root = std::env::temp_dir().join(format!("ygg-static-assets-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let previous = std::env::var_os("YGG_SITE_ROOT");
        std::env::set_var("YGG_SITE_ROOT", &root);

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
            Some(value) => std::env::set_var("YGG_SITE_ROOT", value),
            None => std::env::remove_var("YGG_SITE_ROOT"),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
