//! 笔记编辑器的共享内核。
//!
//! 后台写笔记页（`/admin/notes/new`、`/admin/notes/edit/:id`，见 `pages::admin::note_editor`）
//! 与前台就地编辑共用同一套状态、保存流水线、正文编辑器与设置面板；页头、操作条与
//! 设置抽屉放在哪里由调用方决定。
//!
//! - [`state`]：草稿、已保存笔记与保存状态；[`save`]：串行保存、明确操作与自动保存。
//! - [`composer`]：Tiptap 正文与笔记专用的受保护图片上传。
//! - [`metadata`]、[`history`]：设置抽屉（版本、笔记本、标签、历史版本、回收站）。
//! - [`drafts`]：同一标签页的本地恢复副本与离开保护，写文章页也用。
//! - [`inline`]：前台就地编辑（分包），阅读页与笔记流使用。

pub(crate) mod composer;
pub(crate) mod controls;
pub(crate) mod drafts;
pub(crate) mod history;
pub(crate) mod inline;
pub(crate) mod metadata;
pub(crate) mod save;
pub(crate) mod state;

/// 「标签：Rust, 排错」→ 去空白、去空项；中英文逗号都算分隔。
pub(crate) fn parse_tags(input: &str) -> Vec<String> {
    input
        .split([',', '，'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_tags;

    #[test]
    fn parse_tags_accepts_both_commas_and_drops_blanks() {
        assert_eq!(parse_tags(" Rust，排错, ,读书 "), ["Rust", "排错", "读书"]);
        assert!(parse_tags("  ").is_empty());
    }
}
