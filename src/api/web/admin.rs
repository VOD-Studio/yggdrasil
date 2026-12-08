//! 站长后台 HTTP 接口。浏览器与兼容期客户端使用相同的 JSON 契约。

use axum::http::HeaderMap;
use axum::{routing::post, Router};

use super::legacy_json;
use crate::api::database::sql_console::ExecuteSqlOpts;
use crate::api::mcp_tokens::TokenLifetime;
use crate::api::posts::{AdminPostQuery, BatchPostAction};
use crate::api::{
    admin_stats, assets, comments, database, friends, logs, mcp_tokens, posts, profile, settings,
};
use crate::models::asset::{AssetFilter, AssetSort};
use crate::models::mcp_token::{NoteGrant, TokenScope};
use crate::models::settings::SiteSettings;

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    post_endpoints! {
        "get_admin_nav_counts" => GetAdminNavCounts {  } => admin_stats::get_admin_nav_counts_request [headers],
        "batch_delete_assets" => BatchDeleteAssets { ids: Vec<String> } => assets::delete::batch_delete_assets_request [headers],
        "delete_asset" => DeleteAsset { id: String } => assets::delete::delete_asset_request [headers],
        "list_assets" => ListAssets { filter: AssetFilter, query: String, sort: AssetSort, page: i32 } => assets::list::list_assets_request [headers],
        "list_picker_assets" => ListPickerAssets { query: String, page: i32 } => assets::list::list_picker_assets_request [headers],
        "purge_orphan_assets" => PurgeOrphanAssets {  } => assets::delete::purge_orphan_assets_request [headers],
        "rebuild_assets_index" => RebuildAssetsIndex {  } => assets::rebuild::rebuild_assets_index_request [headers],
        "update_asset_alt" => UpdateAssetAlt { id: String, alt: String } => assets::delete::update_asset_alt_request [headers],
        "approve_comment" => ApproveComment { id: i64 } => comments::approve_comment_request [headers],
        "batch_update_comment_status" => BatchUpdateCommentStatus { ids: Vec<i64>, status: String } => comments::batch_update_comment_status_request [headers],
        "get_all_comments" => GetAllComments { page: i32, status: Option<String> } => comments::get_all_comments_request [headers],
        "restore_comments" => RestoreComments { ids: Vec<i64> } => comments::restore_comments_request [headers],
        "spam_comment" => SpamComment { id: i64 } => comments::spam_comment_request [headers],
        "trash_comment" => TrashComment { id: i64 } => comments::trash_comment_request [headers],
        "create_backup" => CreateBackup {  } => database::backup::create_backup_request [headers],
        "delete_backup" => DeleteBackup { filename: String } => database::backup::delete_backup_request [headers],
        "execute_sql" => ExecuteSql { sql: String, opts: ExecuteSqlOpts } => database::sql_console::execute_sql_request [headers],
        "get_db_schema" => GetDbSchema {  } => database::schema::get_db_schema_request [headers],
        "get_db_status" => GetDbStatus {  } => database::status::get_db_status_request [headers],
        "get_server_status" => GetServerStatus {  } => database::system_status::get_server_status_request [headers],
        "get_task_progress" => GetTaskProgress { task_id: String } => database::tasks::get_task_progress_request [headers],
        "list_backups" => ListBackups {  } => database::backup::list_backups_request [headers],
        "restore_backup" => RestoreBackup { filename: String, confirm: bool } => database::backup::restore_backup_request [headers],
        "create_friend_link" => CreateFriendLink { name: String, url: String, avatar_url: Option<String>, description: String, sort_order: i32, is_active: Option<bool> } => friends::create_friend_link_request [headers],
        "delete_friend_link" => DeleteFriendLink { id: i32 } => friends::delete_friend_link_request [headers],
        "list_all_friend_links" => ListAllFriendLinks {  } => friends::list_all_friend_links_request [headers],
        "update_friend_link" => UpdateFriendLink { id: i32, name: String, url: String, avatar_url: Option<String>, description: String, sort_order: i32, is_active: bool } => friends::update_friend_link_request [headers],
        "export_logs" => ExportLogs { levels: Vec<String>, target: Option<String>, query: Option<String> } => logs::export_logs_request [headers],
        "get_log_settings" => GetLogSettings {  } => logs::get_log_settings_request [headers],
        "get_log_targets" => GetLogTargets {  } => logs::get_log_targets_request [headers],
        "get_logs" => GetLogs { levels: Vec<String>, target: Option<String>, query: Option<String>, before_id: Option<i64>, limit: i32 } => logs::get_logs_request [headers],
        "update_log_settings" => UpdateLogSettings { retention_days: i32, max_rows: i32 } => logs::update_log_settings_request [headers],
        "create_mcp_token" => CreateMcpToken { name: String, scope: TokenScope, lifetime: TokenLifetime, notes: Option<crate::models::mcp_token::NoteGrant> } => mcp_tokens::create_mcp_token_request [headers],
        "get_mcp_client_configs" => GetMcpClientConfigs { token: String } => mcp_tokens::get_mcp_client_configs_request [headers],
        "list_mcp_tokens" => ListMcpTokens {  } => mcp_tokens::list_mcp_tokens_request [headers],
        "reveal_mcp_token" => RevealMcpToken { id: String } => mcp_tokens::reveal_mcp_token_request [headers],
        "revoke_mcp_token" => RevokeMcpToken { id: String } => mcp_tokens::revoke_mcp_token_request [headers],
        "update_mcp_token_permissions" => UpdateMcpTokenPermissions { id: String, scope: TokenScope, notes: NoteGrant } => mcp_tokens::update_mcp_token_permissions_request [headers],
        "batch_posts" => BatchPosts { post_ids: Vec<i32>, action: BatchPostAction } => posts::batch_posts_request [headers],
        "batch_purge_posts" => BatchPurgePosts { post_ids: Vec<i32> } => posts::batch_purge_posts_request [headers],
        "batch_restore_posts" => BatchRestorePosts { post_ids: Vec<i32> } => posts::batch_restore_posts_request [headers],
        "check_markdown_roundtrip" => CheckMarkdownRoundtrip { original: String, roundtrip: String } => posts::check_markdown_roundtrip_request [headers],
        "create_post" => CreatePost { title: String, slug: Option<String>, summary: Option<String>, content_md: String, status: String, tags: Vec<String>, cover_image: Option<String> } => posts::create_post_request [headers],
        "delete_post" => DeletePost { post_id: i32 } => posts::delete_post_request [headers],
        "empty_trash" => EmptyTrash {  } => posts::empty_trash_request [headers],
        "get_post_by_id" => GetPostById { post_id: i32 } => posts::get_post_by_id_request [headers],
        "get_post_preview" => GetPostPreview { slug: String } => posts::get_post_preview_request [headers],
        "get_post_stats" => GetPostStats {  } => posts::get_post_stats_request [headers],
        "list_deleted_posts" => ListDeletedPosts { page: i32, per_page: i32 } => posts::list_deleted_posts_request [headers],
        "list_posts" => ListPosts { page: i32, per_page: i32, query: AdminPostQuery } => posts::list_posts_request [headers],
        "purge_post" => PurgePost { post_id: i32 } => posts::purge_post_request [headers],
        "rebuild_content_html" => RebuildContentHtml { rebuild_all: bool, after_id: i32 } => posts::rebuild_content_html_request [headers],
        "rebuild_post_content_html" => RebuildPostContentHtml { post_id: i32 } => posts::rebuild_post_content_html_request [headers],
        "render_mermaid_preview" => RenderMermaidPreview { source: String } => posts::render_mermaid_preview_request [headers],
        "restore_post" => RestorePost { post_id: i32 } => posts::restore_post_request [headers],
        "change_password" => ChangePassword { current_password: String, new_password: String, revoke_mcp_tokens: bool } => profile::change_password_request [headers],
        "get_profile" => GetProfile {  } => profile::get_profile_request [headers],
        "update_profile" => UpdateProfile { email: String, display_name: Option<String>, avatar_url: Option<String> } => profile::update_profile_request [headers],
        "get_asset_purge_settings" => GetAssetPurgeSettings {  } => settings::get_asset_purge_settings_request [headers],
        "get_backup_settings" => GetBackupSettings {  } => settings::get_backup_settings_request [headers],
        "get_image_cache_settings" => GetImageCacheSettings {  } => settings::get_image_cache_settings_request [headers],
        "get_image_limit_settings" => GetImageLimitSettings {  } => settings::get_image_limit_settings_request [headers],
        "get_rate_limit_settings" => GetRateLimitSettings {  } => settings::get_rate_limit_settings_request [headers],
        "get_runner_settings" => GetRunnerSettings {  } => settings::get_runner_settings_request [headers],
        "get_security_settings" => GetSecuritySettings {  } => settings::get_security_settings_request [headers],
        "get_ssr_cache_settings" => GetSsrCacheSettings {  } => settings::get_ssr_cache_settings_request [headers],
        "get_system_info" => GetSystemInfo {  } => settings::get_system_info_request [headers],
        "get_trash_settings" => GetTrashSettings {  } => settings::get_trash_settings_request [headers],
        "get_upload_settings" => GetUploadSettings {  } => settings::get_upload_settings_request [headers],
        "get_webp_settings" => GetWebpSettings {  } => settings::get_webp_settings_request [headers],
        "update_asset_purge_settings" => UpdateAssetPurgeSettings { auto_purge_enabled: bool, retention_days: i32 } => settings::update_asset_purge_settings_request [headers],
        "update_backup_settings" => UpdateBackupSettings { auto_enabled: bool, time_utc: String, retention_count: i32, include_uploads: bool } => settings::update_backup_settings_request [headers],
        "update_image_cache_settings" => UpdateImageCacheSettings { disk_cache_max_mb: u32, disk_cache_max_age_hours: u32 } => settings::update_image_cache_settings_request [headers],
        "update_image_limit_settings" => UpdateImageLimitSettings { max_dimension: u32, max_pixels: u64, dimensions_cache_ttl_secs: u64 } => settings::update_image_limit_settings_request [headers],
        "update_rate_limit_settings" => UpdateRateLimitSettings { strict_per_sec: u32, strict_burst: u32, upload_per_sec: u32, upload_burst: u32, image_per_sec: u32, image_burst: u32, comment_per_sec: u32, comment_burst: u32, comment_upload_per_sec: u32, comment_upload_burst: u32, comment_upload_daily: u32, code_exec_per_sec: u32, code_exec_burst: u32, code_exec_daily: u32, unknown_per_sec: u32, unknown_burst: u32, mcp_per_sec: u32, mcp_burst: u32, mcp_upload_per_sec: u32, mcp_upload_burst: u32, gc_interval_secs: u32 } => settings::update_rate_limit_settings_request [headers],
        "update_runner_settings" => UpdateRunnerSettings { allow_network: bool, max_concurrent: u32, max_cpu_cores: f64, max_memory_mb: u32, max_timeout_secs: u32, max_output_bytes: u64, max_source_bytes: u64, queue_timeout_secs: u32, task_ttl_secs: u32, languages: Option<String> } => settings::update_runner_settings_request [headers],
        "update_security_settings" => UpdateSecuritySettings { app_base_url: String, cookie_secure: bool, trusted_proxy_count: u32, max_sessions_per_user: u32 } => settings::update_security_settings_request [headers],
        "update_site_settings" => UpdateSiteSettings { settings: SiteSettings } => settings::update_site_settings_request [headers],
        "update_ssr_cache_settings" => UpdateSsrCacheSettings { max_page_bytes: u64, edge_ttl_secs: u64 } => settings::update_ssr_cache_settings_request [headers],
        "update_trash_settings" => UpdateTrashSettings { auto_purge_enabled: bool, retention_days: i32 } => settings::update_trash_settings_request [headers],
        "update_upload_settings" => UpdateUploadSettings { concurrency: i32 } => settings::update_upload_settings_request [headers],
        "update_webp_settings" => UpdateWebpSettings { quality: f32, method: u32 } => settings::update_webp_settings_request [headers],
    }
    .route("/api/update_post", post(update_post))
}

#[derive(serde::Deserialize)]
struct UpdatePost {
    post_id: i32,
    title: String,
    slug: Option<String>,
    summary: Option<String>,
    content_md: String,
    status: String,
    tags: Vec<String>,
    cover_image: Option<String>,
    expected_updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn update_post(request: axum::extract::Request) -> axum::response::Response {
    legacy_json(
        "/api/update_post",
        request,
        |args: UpdatePost, headers| async move {
            let result = posts::update_post_request(
                Some(&headers),
                args.post_id,
                args.title,
                args.slug,
                args.summary,
                args.content_md,
                args.status,
                args.tags,
                args.cover_image,
                args.expected_updated_at,
            )
            .await;
            (result, HeaderMap::new())
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::UpdatePost;

    #[test]
    fn update_post_json_allows_omitting_expected_updated_at() {
        let payload = serde_json::json!({
            "post_id": 1,
            "title": "标题",
            "slug": null,
            "summary": null,
            "content_md": "正文",
            "status": "draft",
            "tags": [],
            "cover_image": null
        });
        let req: UpdatePost = serde_json::from_value(payload).expect("向后兼容缺省版本号");
        assert!(req.expected_updated_at.is_none());
    }
}
