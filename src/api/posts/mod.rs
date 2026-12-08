//! 文章读写、聚合与搜索接口。

mod archive;
mod batch;
mod editor;
pub(crate) mod helpers;
mod list;
pub(crate) mod queries;
mod read;
mod rebuild;
mod search;
pub(crate) mod service;
mod stats;
mod suggest;
mod trash;
mod types;
mod validation;
mod write;

pub(crate) use batch::batch_posts_request;
pub(crate) use editor::{check_markdown_roundtrip_request, render_mermaid_preview_request};
pub(crate) use list::{
    list_deleted_posts_request, list_posts_request, load_admin_posts, load_deleted_posts,
};
pub(crate) use queries::{load_post_for_edit, EditablePost};
pub(crate) use read::{get_post_by_id_request, get_post_preview_request};
pub(crate) use rebuild::{rebuild_content_html_request, rebuild_post_content_html_request};
pub(crate) use stats::get_post_stats_request;
pub(crate) use trash::{
    batch_purge_posts_request, batch_restore_posts_request, empty_trash_request,
    purge_post_request, restore_post_request,
};
pub(crate) use write::{create_post_request, delete_post_request, update_post_request};

pub use archive::{
    list_archive_posts, posts_per_year, ArchiveResponse, YearCount, ARCHIVE_PAGE_SIZE,
};
pub(crate) use list::list_public_tags;
pub use list::list_tags;
pub use list::{get_posts_by_tag, list_published_posts};
pub use read::latest_post_outline;
pub(crate) use read::load_public_post;
pub use read::{get_post_by_slug, get_public_post_by_slug};
pub(crate) use search::search_posts_request;
pub(crate) use stats::load_post_stats;
pub(crate) use suggest::suggest_posts_request;
pub use suggest::{recommend_for_path, PathRecommendations};
pub(crate) use trash::restore_post_impl;
pub use types::*;
