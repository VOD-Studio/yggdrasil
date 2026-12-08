//! 文章模块：提供文章的 CRUD、列表、搜索、标签聚合与统计等 server function。
//!
//! 所有 Leptos server function 均注册在 `/api` 路径下，供前端与服务端调用。
//! 仅在 `feature = "server"` 启用的服务端构建中执行数据库操作与缓存失效。

#![allow(clippy::unused_unit, deprecated, unused_imports)]

#[cfg(feature = "server")]
mod archive;
mod batch;
mod editor;
pub(crate) mod helpers;
mod list;
#[cfg(feature = "server")]
pub(crate) mod queries;
mod read;
mod rebuild;
#[cfg(feature = "server")]
mod search;
#[cfg(feature = "server")]
pub(crate) mod service;
mod stats;
mod suggest;
mod trash;
mod types;
#[cfg(feature = "server")]
mod validation;
mod write;

#[cfg(feature = "server")]
pub(crate) use batch::batch_posts_request;
#[cfg(feature = "server")]
pub(crate) use editor::{check_markdown_roundtrip_request, render_mermaid_preview_request};
#[cfg(feature = "server")]
pub(crate) use list::{
    list_deleted_posts_request, list_posts_request, load_admin_posts, load_deleted_posts,
};
#[cfg(feature = "server")]
pub(crate) use queries::{load_post_for_edit, EditablePost};
#[cfg(feature = "server")]
pub(crate) use read::{get_post_by_id_request, get_post_preview_request};
#[cfg(feature = "server")]
pub(crate) use rebuild::{rebuild_content_html_request, rebuild_post_content_html_request};
#[cfg(feature = "server")]
pub(crate) use stats::get_post_stats_request;
#[cfg(feature = "server")]
pub(crate) use trash::{
    batch_purge_posts_request, batch_restore_posts_request, empty_trash_request,
    purge_post_request, restore_post_request,
};
#[cfg(feature = "server")]
pub(crate) use write::{create_post_request, delete_post_request, update_post_request};

#[cfg(feature = "server")]
pub use archive::{
    list_archive_posts, posts_per_year, ArchiveResponse, YearCount, ARCHIVE_PAGE_SIZE,
};
/// 后台列表批量操作（发布、转为草稿、移到回收站）。
pub use batch::batch_posts;
/// 后台编辑器的 Mermaid 预览与富文本往返渲染一致性检查。
pub use editor::{check_markdown_roundtrip, render_mermaid_preview};
#[cfg(feature = "server")]
pub(crate) use list::list_public_tags;
#[cfg(feature = "server")]
pub use list::{get_posts_by_tag, list_published_posts};
/// 文章列表与标签云查询。
pub use list::{list_deleted_posts, list_posts, list_tags};
#[cfg(feature = "server")]
pub use read::latest_post_outline;
#[cfg(feature = "server")]
pub(crate) use read::load_public_post;
/// 文章详情。
pub use read::{get_post_by_id, get_post_by_slug, get_post_preview, get_public_post_by_slug};
/// 重新渲染文章的 Markdown HTML 与目录（批量 / 单篇）。
pub use rebuild::{rebuild_content_html, rebuild_post_content_html};
/// 全文搜索已发布文章。
#[cfg(feature = "server")]
pub(crate) use search::search_posts_request;
/// 获取文章统计信息。
pub use stats::get_post_stats;
#[cfg(feature = "server")]
pub(crate) use stats::load_post_stats;
#[cfg(feature = "server")]
pub(crate) use suggest::{query_suggestions, suggest_posts_request};
/// 搜索面板（⌘K）与 404 页面的文章建议。
pub use suggest::{recommend_for_path, suggest_posts, PathRecommendations};
#[cfg(feature = "server")]
pub(crate) use trash::restore_post_impl;
/// 回收站操作（恢复、彻底删除、批量操作、清空）。
pub use trash::{batch_purge_posts, batch_restore_posts, empty_trash, purge_post, restore_post};
/// 文章 API 的请求与响应数据结构。
pub use types::*;
/// 文章写操作（创建、更新、软删除）。
pub use write::{create_post, delete_post, update_post};
