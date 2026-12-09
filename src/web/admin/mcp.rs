//! MCP 接入页面只首屏输出令牌摘要。操作时由服务端生成接入配置。

use askama::Template;
use axum::extract::{OriginalUri, Path};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::api::{admin_stats, mcp_tokens};
use crate::components::admin_layout::AdminPage;
use crate::models::mcp_token::{McpTokenSummary, TokenScope};
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{to_local, ymd};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Mcp);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (list, counts) = tokio::join!(
        TokensView::load(user.id),
        admin_stats::load_admin_nav_counts()
    );
    render(&McpDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Mcp, Some(&user), counts.ok()),
        list,
        script: static_assets::url(static_assets::ADMIN_MCP_JS),
        highlight: static_assets::url(static_assets::HIGHLIGHT_CSS),
    })
}

pub(super) async fn fragment(user: Option<Extension<SessionUser>>) -> Response {
    match user {
        Some(Extension(user)) => render(&TokensView::load(user.id).await),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

pub(super) async fn configs(
    user: Option<Extension<SessionUser>>,
    Path(id): Path<String>,
) -> Response {
    let Some(Extension(user)) = user else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match mcp_tokens::load_token_secret(user.id, &id).await {
        Ok(Some(token)) => {
            let config = mcp_tokens::render_client_configs(&token).await;
            Json(TokenConfigs {
                snippets: config
                    .snippets
                    .into_iter()
                    .map(|snippet| ConfigView {
                        prompt: snippet.agent_prompt(),
                        title: snippet.title,
                        content: snippet.content,
                        html: snippet.content_html,
                    })
                    .collect(),
                plaintext: token,
                agent_prompt: config.agent_prompt,
            })
            .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[derive(Serialize)]
struct TokenConfigs {
    plaintext: String,
    agent_prompt: String,
    snippets: Vec<ConfigView>,
}

#[derive(Serialize)]
struct ConfigView {
    title: String,
    content: String,
    html: String,
    prompt: String,
}

#[derive(Template)]
#[template(path = "admin/mcp/admin_mcp.html")]
struct McpDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    list: TokensView,
    script: String,
    highlight: String,
}

#[derive(Template)]
#[template(path = "admin/mcp/admin_mcp_tokens.html")]
struct TokensView {
    rows: Vec<TokenRow>,
    failed: bool,
}

impl TokensView {
    async fn load(user_id: i32) -> Self {
        match mcp_tokens::load_token_summaries(user_id).await {
            Ok(tokens) => Self {
                rows: tokens.into_iter().map(TokenRow::new).collect(),
                failed: false,
            },
            Err(_) => Self {
                rows: Vec::new(),
                failed: true,
            },
        }
    }

    fn options(&self) -> Vec<(&str, &str)> {
        self.rows
            .iter()
            .filter(|row| row.active)
            .map(|row| (row.token.id.as_str(), row.token.name.as_str()))
            .collect()
    }
}

struct TokenRow {
    token: McpTokenSummary,
    active: bool,
    state: &'static str,
    notes: String,
    notebook_ids: String,
}

impl TokenRow {
    fn new(token: McpTokenSummary) -> Self {
        let (active, state) = if token.revoked_at.is_some() {
            (false, "已吊销")
        } else if token.expires_at.is_some_and(|at| at <= Utc::now()) {
            (false, "已过期")
        } else {
            (true, "")
        };
        let grant = &token.notes;
        let notes = if grant.read {
            let operation = if grant.write {
                "读写、公开与收录"
            } else {
                "只读"
            };
            match &grant.notebook_ids {
                Some(ids) => format!("{operation} · {} 个笔记本", ids.len()),
                None => format!("{operation} · 全部笔记本"),
            }
        } else {
            "未授权".to_owned()
        };
        let notebook_ids =
            serde_json::to_string(&grant.notebook_ids).unwrap_or_else(|_| "null".into());
        Self {
            token,
            active,
            state,
            notes,
            notebook_ids,
        }
    }

    fn date(&self, at: &DateTime<Utc>) -> String {
        ymd(&to_local(*at), '-')
    }
}

fn scope_desc(scope: &TokenScope) -> &'static str {
    match scope {
        TokenScope::Read => "仅查询已发布文章",
        TokenScope::Write => "read + 文章、评论、标签、媒体的增删改",
        TokenScope::Admin => "write + 站点设置与代码运行器",
    }
}
