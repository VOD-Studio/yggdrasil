//! 站长后台的 JSON 读写接口。

use axum::http::HeaderMap;
use axum::{routing::post, Router};

use super::json_endpoint;
use crate::api::mcp_tokens::TokenLifetime;
use crate::api::posts::{service::PostDraft, AdminPostQuery, BatchPostAction, UpdatePostRequest};
use crate::api::{assets, comments, database, friends, logs, mcp_tokens, posts, profile, settings};
use crate::models::log::LogSettings;
use crate::models::mcp_token::{NoteGrant, TokenScope};
use crate::models::settings::{
    AssetPurgeSettings, BackupSettings, ImageCacheSettings, ImageLimitSettings, RateLimitSettings,
    RunnerSettings, SecuritySettings, SiteSettings, SsrCacheSettings, TrashSettings,
    UploadSettings, WebpSettings,
};

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    post_endpoints! {
        "batch_delete_assets" => BatchDeleteAssets { ids: Vec<String> } => assets::delete::batch_delete_assets_request [headers],
        "delete_asset" => DeleteAsset { id: String } => assets::delete::delete_asset_request [headers],
        "list_picker_assets" => ListPickerAssets { query: String, page: i32 } => assets::list::list_picker_assets_request [headers],
        "purge_orphan_assets" => PurgeOrphanAssets {} => assets::delete::purge_orphan_assets_request [headers],
        "rebuild_assets_index" => RebuildAssetsIndex {} => assets::rebuild::rebuild_assets_index_request [headers],
        "update_asset_alt" => UpdateAssetAlt { id: String, alt: String } => assets::delete::update_asset_alt_request [headers],
        "batch_update_comment_status" => BatchUpdateCommentStatus { ids: Vec<i64>, status: String } => comments::batch_update_comment_status_request [headers],
        "restore_comments" => RestoreComments { ids: Vec<i64> } => comments::restore_comments_request [headers],
        "create_backup" => CreateBackup {} => database::backup::create_backup_request [headers],
        "delete_backup" => DeleteBackup { filename: String } => database::backup::delete_backup_request [headers],
        "get_db_schema" => GetDbSchema {} => database::schema::get_db_schema_request [headers],
        "get_task_progress" => GetTaskProgress { task_id: String } => database::tasks::get_task_progress_request [headers],
        "list_backups" => ListBackups {} => database::backup::list_backups_request [headers],
        "restore_backup" => RestoreBackup { filename: String, confirm: bool } => database::backup::restore_backup_request [headers],
        "create_friend_link" => CreateFriendLink { name: String, url: String, avatar_url: Option<String>, description: String, sort_order: i32, is_active: Option<bool> } => friends::create_friend_link_request [headers],
        "delete_friend_link" => DeleteFriendLink { id: i32 } => friends::delete_friend_link_request [headers],
        "update_friend_link" => UpdateFriendLink { id: i32, name: String, url: String, avatar_url: Option<String>, description: String, sort_order: i32, is_active: bool } => friends::update_friend_link_request [headers],
        "export_logs" => ExportLogs { levels: Vec<String>, target: Option<String>, query: Option<String> } => logs::export_logs_request [headers],
        "get_log_settings" => GetLogSettings {} => logs::get_log_settings_request [headers],
        "update_log_settings" => LogSettings => logs::update_log_settings_request [headers],
        "create_mcp_token" => CreateMcpToken { name: String, scope: TokenScope, lifetime: TokenLifetime, notes: Option<NoteGrant> } => mcp_tokens::create_mcp_token_request [headers],
        "revoke_mcp_token" => RevokeMcpToken { id: String } => mcp_tokens::revoke_mcp_token_request [headers],
        "update_mcp_token_permissions" => UpdateMcpTokenPermissions { id: String, scope: TokenScope, notes: NoteGrant } => mcp_tokens::update_mcp_token_permissions_request [headers],
        "batch_posts" => BatchPosts { post_ids: Vec<i32>, action: BatchPostAction } => posts::batch_posts_request [headers],
        "batch_purge_posts" => BatchPurgePosts { post_ids: Vec<i32> } => posts::batch_purge_posts_request [headers],
        "batch_restore_posts" => BatchRestorePosts { post_ids: Vec<i32> } => posts::batch_restore_posts_request [headers],
        "check_markdown_roundtrip" => CheckMarkdownRoundtrip { original: String, roundtrip: String } => posts::check_markdown_roundtrip_request [headers],
        "create_post" => PostDraft => posts::create_post_request [headers],
        "update_post" => UpdatePostRequest => posts::update_post_request [headers],
        "delete_post" => DeletePost { post_id: i32 } => posts::delete_post_request [headers],
        "empty_trash" => EmptyTrash {} => posts::empty_trash_request [headers],
        "get_post_stats" => GetPostStats {} => posts::get_post_stats_request [headers],
        "list_posts" => ListPosts { page: i32, per_page: i32, query: AdminPostQuery } => posts::list_posts_request [headers],
        "purge_post" => PurgePost { post_id: i32 } => posts::purge_post_request [headers],
        "rebuild_content_html" => RebuildContentHtml { rebuild_all: bool, after_id: i32 } => posts::rebuild_content_html_request [headers],
        "rebuild_post_content_html" => RebuildPostContentHtml { post_id: i32 } => posts::rebuild_post_content_html_request [headers],
        "render_mermaid_preview" => RenderMermaidPreview { source: String } => posts::render_mermaid_preview_request [headers],
        "restore_post" => RestorePost { post_id: i32 } => posts::restore_post_request [headers],
        "change_password" => ChangePassword { current_password: String, new_password: String, revoke_mcp_tokens: bool } => profile::change_password_request [headers],
        "update_profile" => UpdateProfile { email: String, display_name: Option<String>, avatar_url: Option<String> } => profile::update_profile_request [headers],
        "update_asset_purge_settings" => AssetPurgeSettings => settings::update_asset_purge_settings_request [headers],
        "update_backup_settings" => BackupSettings => settings::update_backup_settings_request [headers],
        "update_image_cache_settings" => ImageCacheSettings => settings::update_image_cache_settings_request [headers],
        "update_image_limit_settings" => ImageLimitSettings => settings::update_image_limit_settings_request [headers],
        "update_rate_limit_settings" => RateLimitSettings => settings::update_rate_limit_settings_request [headers],
        "update_runner_settings" => RunnerSettings => settings::update_runner_settings_request [headers],
        "update_security_settings" => SecuritySettings => settings::update_security_settings_request [headers],
        "update_site_settings" => UpdateSiteSettings { settings: SiteSettings } => settings::update_site_settings_request [headers],
        "update_ssr_cache_settings" => SsrCacheSettings => settings::update_ssr_cache_settings_request [headers],
        "update_trash_settings" => TrashSettings => settings::update_trash_settings_request [headers],
        "update_upload_settings" => UploadSettings => settings::update_upload_settings_request [headers],
        "update_webp_settings" => WebpSettings => settings::update_webp_settings_request [headers],
    }
}

#[cfg(test)]
mod tests {
    use super::UpdatePostRequest;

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
        let req: UpdatePostRequest = serde_json::from_value(payload).expect("向后兼容缺省版本号");
        assert!(req.expected_updated_at.is_none());
    }
}
