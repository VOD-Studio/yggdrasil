//! MCP 访问令牌管理：Leptos server functions。
//!
//! 管理员在后台 `/admin/mcp` 签发/查看/编辑权限/撤销为 AI 客户端（Claude Code / Cursor /
//! Cline）准备的 bearer 令牌。明文 token 仅在签发与「重新查看」时返回给管理员，
//! 数据库只存 AES-GCM 密文（`token_enc`，可解密重查）+ SHA-256 哈希（`token_hash`，
//! 每请求 O(1) 常量查找，见 `src/mcp/auth.rs`）。
//!
//! 鉴权走 cookie session（`get_current_admin_user`），与其它后台 server-fn 一致；
//! MCP 工具路径（bearer）无法调用这些 server-fn——那是 `src/mcp/tools/*` 的职责。

#![allow(clippy::unused_unit, deprecated)]

use crate::api::error::ApiError;
use crate::models::mcp_token::{CreateTokenResponse, McpTokenSummary, NoteGrant, TokenScope};

#[cfg(feature = "server")]
use crate::api::error::AppError;
#[cfg(feature = "server")]
use crate::db::pool::get_conn;
#[cfg(feature = "server")]
use crate::highlight::server::highlight_code;
#[cfg(feature = "server")]
use crate::mcp::auth::{hash_token, TOKEN_PREFIX};
#[cfg(feature = "server")]
use crate::mcp::crypto::{decrypt_token, encrypt_token};
#[cfg(feature = "server")]
use crate::models::mcp_token::McpToken;

/// 令牌有效期预设：管理员在 UI 上从下拉菜单选择。
///
/// 序列化形式供前端选择回传（`days1` / `days7` / `days30` / `days90` / `never`）。
/// `Never` 对应 `expires_at = NULL`（长期令牌）；其余按当前时间 + N 天计算。
#[derive(Debug, Clone, Copy, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TokenLifetime {
    /// 1 天（默认推荐：最小权限、轮换友好）。
    Days1,
    /// 7 天。
    Days7,
    /// 30 天。
    Days30,
    /// 90 天。
    Days90,
    /// 永不过期（`expires_at = NULL`）。仅用于可信长期客户端。
    Never,
}

impl TokenLifetime {
    /// 计算签发时刻对应的过期时间戳（UTC）。`Never` 返回 `None`。
    #[cfg(feature = "server")]
    fn expires_at(self) -> Option<chrono::DateTime<chrono::Utc>> {
        let now = chrono::Utc::now();
        match self {
            TokenLifetime::Days1 => Some(now + chrono::Duration::days(1)),
            TokenLifetime::Days7 => Some(now + chrono::Duration::days(7)),
            TokenLifetime::Days30 => Some(now + chrono::Duration::days(30)),
            TokenLifetime::Days90 => Some(now + chrono::Duration::days(90)),
            TokenLifetime::Never => None,
        }
    }
}

admin_endpoint! {
    CreateMcpToken, "create_mcp_token", create_mcp_token_request(headers);
    /// 签发新的 MCP 令牌（明文仅随响应返回，库内存密文与哈希）。仅 admin。
    pub async fn create_mcp_token(
        name: String,
        scope: TokenScope,
        lifetime: TokenLifetime,
        notes: Option<crate::models::mcp_token::NoteGrant>,
    ) -> Result<CreateTokenResponse, ApiError> {
        let admin = crate::api::auth::admin_user_request(headers).await?;

        let name = name.trim().to_string();
        crate::models::mcp_token::validate_token_name(&name)
            .map_err(|message| AppError::BadRequest(message.to_string()))?;

        if crate::mcp::crypto::mcp_enc_key().is_none() {
            return Err(AppError::Internal("MCP_TOKEN_ENC_KEY 未设置").into());
        }

        // 明文 token：`ygg_` + 32 字节随机数 hex（64 hex 字符）。
        let mut bytes = [0u8; 32];
        rand::TryRng::try_fill_bytes(&mut rand::rngs::SysRng, &mut bytes)
            .map_err(|_| AppError::Internal("令牌随机数生成失败"))?;
        let plaintext = format!("{TOKEN_PREFIX}{}", hex::encode(bytes));
        let hash = hash_token(&plaintext);
        let enc = encrypt_token(&plaintext).ok_or(AppError::Internal("MCP 令牌加密失败"))?;
        let id = uuid::Uuid::new_v4();
        let expires_at = lifetime.expires_at();
        let scope_str = scope.as_str();

        let client = get_conn().await.map_err(AppError::db_conn)?;
        let notes = validate_note_grant(&client, admin.id, notes.unwrap_or_default()).await?;

        let row = client
            .query_one(
                "INSERT INTO mcp_tokens \
                    (id, user_id, name, scope, token_enc, token_hash, expires_at, notes_read, notes_write, notebook_ids) \
                 VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
                 RETURNING id::text, user_id, name, scope, created_at, expires_at, \
                           last_used_at, revoked_at, notes_read, notes_write, notebook_ids",
                &[&id, &admin.id, &name, &scope_str, &enc, &hash, &expires_at, &notes.read, &notes.write, &notes.notebook_ids],
            )
            .await
            .map_err(AppError::query)?;

        let token = row_to_mcp_token_meta(&row);
        Ok(CreateTokenResponse {
            summary: token.into(),
            plaintext,
        })
    }
}

admin_endpoint! {
    UpdateMcpTokenPermissions, "update_mcp_token_permissions", update_mcp_token_permissions_request(headers);
    /// 修改本人名下有效令牌的权限，不轮换密钥，也不修改有效期。
    pub async fn update_mcp_token_permissions(
        id: String,
        scope: TokenScope,
        notes: NoteGrant,
    ) -> Result<(), ApiError> {
        let admin = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;
        save_token_permissions(&client, admin.id, &id, scope, notes).await?;
        Ok(())
    }
}

#[cfg(feature = "server")]
async fn validate_note_grant(
    client: &tokio_postgres::Client,
    owner_id: i32,
    mut notes: NoteGrant,
) -> Result<NoteGrant, AppError> {
    notes.read |= notes.write;
    if !notes.read {
        notes.notebook_ids = None;
    }
    if let Some(ids) = notes.notebook_ids.as_mut() {
        ids.sort_unstable();
        ids.dedup();
        let owned: i64 = client
            .query_one(
                "SELECT COUNT(*) FROM notebooks WHERE owner_id=$1 AND id=ANY($2)",
                &[&owner_id, &ids.as_slice()],
            )
            .await
            .map_err(AppError::query)?
            .get(0);
        if ids.is_empty() || owned != ids.len() as i64 {
            return Err(AppError::BadRequest("请选择自己拥有的笔记本".into()));
        }
    }
    Ok(notes)
}

#[cfg(feature = "server")]
async fn save_token_permissions(
    client: &tokio_postgres::Client,
    owner_id: i32,
    id: &str,
    scope: TokenScope,
    notes: NoteGrant,
) -> Result<(), AppError> {
    let invalid_token = || AppError::BadRequest("令牌不存在或已失效，请刷新列表".into());
    let id = uuid::Uuid::parse_str(id).map_err(|_| invalid_token())?;
    let notes = validate_note_grant(client, owner_id, notes).await?;
    let changed = client
        .execute(
            "UPDATE mcp_tokens SET scope=$3, notes_read=$4, notes_write=$5, notebook_ids=$6 \
             WHERE id=$1 AND user_id=$2 AND revoked_at IS NULL \
               AND (expires_at IS NULL OR expires_at>NOW())",
            &[
                &id,
                &owner_id,
                &scope.as_str(),
                &notes.read,
                &notes.write,
                &notes.notebook_ids,
            ],
        )
        .await
        .map_err(AppError::query)?;
    if changed == 0 {
        return Err(invalid_token());
    }
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod permission_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires DATABASE_URL; uses connection-local temporary tables"]
    async fn edit_permissions_preserves_token_and_enforces_ownership_and_validity() {
        let url = std::env::var("DATABASE_URL").unwrap();
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        let connection = tokio::spawn(connection);
        client.batch_execute(
            "CREATE TEMP TABLE notebooks (id INT PRIMARY KEY, owner_id INT NOT NULL);
             INSERT INTO notebooks VALUES (10,1),(20,2);
             CREATE TEMP TABLE mcp_tokens (
                 id UUID PRIMARY KEY, user_id INT NOT NULL, scope TEXT NOT NULL,
                 notes_read BOOLEAN DEFAULT false, notes_write BOOLEAN DEFAULT false,
                 notebook_ids INT[], revoked_at TIMESTAMPTZ, expires_at TIMESTAMPTZ,
                 token_hash TEXT DEFAULT 'original-hash', token_enc TEXT DEFAULT 'original-ciphertext'
             )"
        ).await.unwrap();
        let id = uuid::Uuid::new_v4();
        client
            .execute(
                "INSERT INTO mcp_tokens(id,user_id,scope) VALUES($1,1,'admin')",
                &[&id],
            )
            .await
            .unwrap();
        let grant = NoteGrant {
            read: false,
            write: true,
            notebook_ids: Some(vec![10, 10]),
        };
        save_token_permissions(&client, 1, &id.to_string(), TokenScope::Read, grant)
            .await
            .unwrap();
        let row = client
            .query_one("SELECT * FROM mcp_tokens WHERE id=$1", &[&id])
            .await
            .unwrap();
        assert!(row.get::<_, bool>("notes_read"));
        assert!(row.get::<_, bool>("notes_write"));
        assert_eq!(row.get::<_, Vec<i32>>("notebook_ids"), vec![10]);
        assert_eq!(row.get::<_, String>("scope"), "read");
        assert_eq!(row.get::<_, String>("token_hash"), "original-hash");
        assert_eq!(row.get::<_, String>("token_enc"), "original-ciphertext");
        assert!(row
            .get::<_, Option<chrono::DateTime<chrono::Utc>>>("expires_at")
            .is_none());

        for ids in [vec![], vec![20], vec![10, 20], vec![999]] {
            assert!(save_token_permissions(
                &client,
                1,
                &id.to_string(),
                TokenScope::Admin,
                NoteGrant {
                    read: true,
                    write: false,
                    notebook_ids: Some(ids)
                }
            )
            .await
            .is_err());
        }
        for (owner, target) in [
            (2, id.to_string()),
            (1, uuid::Uuid::new_v4().to_string()),
            (1, "invalid".into()),
        ] {
            assert!(save_token_permissions(
                &client,
                owner,
                &target,
                TokenScope::Admin,
                NoteGrant::default()
            )
            .await
            .is_err());
        }
        let row = client
            .query_one(
                "SELECT scope,notes_write,notebook_ids FROM mcp_tokens WHERE id=$1",
                &[&id],
            )
            .await
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "read");
        assert!(row.get::<_, bool>(1));
        assert_eq!(row.get::<_, Vec<i32>>(2), vec![10]);

        // 改为全部笔记本，然后收回笔记访问；关闭授权时清除无效的旧范围。
        save_token_permissions(
            &client,
            1,
            &id.to_string(),
            TokenScope::Write,
            NoteGrant {
                read: true,
                write: false,
                notebook_ids: None,
            },
        )
        .await
        .unwrap();
        save_token_permissions(
            &client,
            1,
            &id.to_string(),
            TokenScope::Write,
            NoteGrant {
                read: false,
                write: false,
                notebook_ids: Some(vec![999]),
            },
        )
        .await
        .unwrap();
        let row = client
            .query_one(
                "SELECT notes_read,notes_write,notebook_ids FROM mcp_tokens WHERE id=$1",
                &[&id],
            )
            .await
            .unwrap();
        assert!(!row.get::<_, bool>(0));
        assert!(!row.get::<_, bool>(1));
        assert!(row.get::<_, Option<Vec<i32>>>(2).is_none());
        for sql in [
            "UPDATE mcp_tokens SET expires_at=NOW()-INTERVAL '1 second' WHERE id=$1",
            "UPDATE mcp_tokens SET expires_at=NULL,revoked_at=NOW() WHERE id=$1",
        ] {
            client.execute(sql, &[&id]).await.unwrap();
            assert!(save_token_permissions(
                &client,
                1,
                &id.to_string(),
                TokenScope::Admin,
                NoteGrant::default()
            )
            .await
            .is_err());
            let scope: String = client
                .query_one("SELECT scope FROM mcp_tokens WHERE id=$1", &[&id])
                .await
                .unwrap()
                .get(0);
            assert_eq!(scope, "write");
        }
        drop(client);
        connection.await.unwrap().unwrap();
    }
}

admin_endpoint! {
    ListMcpTokens, "list_mcp_tokens", list_mcp_tokens_request(headers);
    /// 列出当前管理员名下的全部令牌（按 `created_at DESC` 排序，不含密钥材料）。仅 admin。
    pub async fn list_mcp_tokens() -> Result<Vec<McpTokenSummary>, ApiError> {
        let admin = crate::api::auth::admin_user_request(headers).await?;
        load_token_summaries(admin.id).await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_token_summaries(user_id: i32) -> Result<Vec<McpTokenSummary>, ApiError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;

    let rows = client
        .query(
            "SELECT id::text, user_id, name, scope, created_at, expires_at, \
                    last_used_at, revoked_at, notes_read, notes_write, notebook_ids \
             FROM mcp_tokens \
             WHERE user_id = $1 \
             ORDER BY created_at DESC",
            &[&user_id],
        )
        .await
        .map_err(AppError::query)?;

    Ok(rows
        .iter()
        .map(row_to_mcp_token_meta)
        .map(McpTokenSummary::from)
        .collect())
}

admin_endpoint! {
    RevealMcpToken, "reveal_mcp_token", reveal_mcp_token_request(headers);
    /// 重新查看令牌明文；找不到、非本人或不可解密均返回 `None`（不区分原因防探测）。仅 admin。
    pub async fn reveal_mcp_token(id: String) -> Result<Option<String>, ApiError> {
        let admin = crate::api::auth::admin_user_request(headers).await?;
        load_token_secret(admin.id, &id).await
    }
}

#[cfg(feature = "server")]
pub(crate) async fn load_token_secret(user_id: i32, id: &str) -> Result<Option<String>, ApiError> {
    let client = get_conn().await.map_err(AppError::db_conn)?;

    let Ok(id) = uuid::Uuid::parse_str(id) else {
        return Ok(None);
    };

    let row = client
        .query_opt(
            "SELECT token_enc FROM mcp_tokens WHERE id = $1::uuid AND user_id = $2",
            &[&id, &user_id],
        )
        .await
        .map_err(AppError::query)?;

    Ok(row
        .map(|r| r.get::<_, String>("token_enc"))
        .and_then(|enc| decrypt_token(&enc)))
}

admin_endpoint! {
    RevokeMcpToken, "revoke_mcp_token", revoke_mcp_token_request(headers);
    /// 撤销令牌（软删除：置 `revoked_at = now()`）；找不到或非本人静默无操作。仅 admin。
    pub async fn revoke_mcp_token(id: String) -> Result<(), ApiError> {
        let admin = crate::api::auth::admin_user_request(headers).await?;
        let client = get_conn().await.map_err(AppError::db_conn)?;

        let Ok(id) = uuid::Uuid::parse_str(&id) else {
            return Ok(());
        };

        client
            .execute(
                "UPDATE mcp_tokens SET revoked_at = NOW() \
                 WHERE id = $1::uuid AND user_id = $2 AND revoked_at IS NULL",
                &[&id, &admin.id],
            )
            .await
            .map_err(AppError::query)?;

        Ok(())
    }
}

/// 把数据库行解析为令牌元数据（不含明文；密文/哈希已 `#[serde(skip)]`，这里置空）。
///
/// `scope` 列存的是字符串；非法值（理论不可能，除非手工改库）按 read 兜底并记日志，
/// 不 panic。
#[cfg(feature = "server")]
fn row_to_mcp_token_meta(row: &tokio_postgres::Row) -> McpToken {
    let scope_str: String = row.get("scope");
    let scope = TokenScope::from_db(&scope_str).unwrap_or_else(|| {
        tracing::warn!(scope = %scope_str, "mcp_tokens.scope 非法值，兜底为 read");
        TokenScope::Read
    });
    McpToken {
        id: row.get("id"),
        user_id: row.get("user_id"),
        name: row.get("name"),
        scope,
        notes: crate::models::mcp_token::NoteGrant {
            read: row.get("notes_read"),
            write: row.get("notes_write"),
            notebook_ids: row.get("notebook_ids"),
        },
        token_enc: String::new(),
        token_hash: String::new(),
        created_at: row.get("created_at"),
        expires_at: row.get("expires_at"),
        last_used_at: row.get("last_used_at"),
        revoked_at: row.get("revoked_at"),
    }
}

/// 单个客户端配置片段：标题 + 原始文本（供复制）+ syntect 高亮 HTML（供展示）。
///
/// 高亮 HTML 由 `crate::highlight::server::highlight_code` 生成（spaced CSS class 风格，
/// 配合 `public/highlight.css`）；前端需将其置于 `.md-content pre code` 作用域下，
/// 对应文章高亮 CSS 对正文和组件图鉴的选择器作用域。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct McpConfigSnippet {
    /// 显示标题（含客户端名与目标文件路径）。
    pub title: String,
    /// 原始配置文本（供「复制」按钮复制，未高亮）。
    pub content: String,
    /// syntect 高亮后的 HTML（`<span>` 序列，无 `<pre>/<code>` 外壳）。
    pub content_html: String,
}

impl McpConfigSnippet {
    /// 将原始配置作为 JSON 字符串嵌入一句话，保留 TOML 换行及特殊字符。
    pub fn agent_prompt(&self) -> String {
        format!(
            "请帮我接入 Yggdrasil MCP，目标客户端及配置位置为 {}，\
             配置内容为以下 JSON 字符串（请先解码字符串，再按原生格式合并）：{}；\
             请先读取实际生效的配置，保留其他服务和设置，已有同名服务则更新而不重复添加，\
             将令牌仅写入本地配置并避免提交到 Git 或在回复中展示，\
             完成后验证连接及工具列表，若需重启或当前会话无法加载请明确告知。",
            self.title,
            serde_json::json!(self.content),
        )
    }
}

/// 各客户端 MCP 配置片段集合。
///
/// 由 `get_mcp_client_configs` server fn 返回。`ClientConfigs`（在 `src/mcp/config.rs`）
/// 是 server-only（`mcp` 模块整体 `#[cfg(feature = "server")]` 门控）；这里把每个片段的
/// 原始文本与高亮 HTML 打包为可两端共享的 DTO，让 WASM 前端单次请求即可渲染带高亮的配置块。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct McpClientConfigs {
    /// 携带端点与令牌、适配当前 Agent 所用客户端的一句话指令。
    pub agent_prompt: String,
    /// 有序配置片段（标题、原始文本、高亮 HTML）。
    pub snippets: Vec<McpConfigSnippet>,
}

admin_endpoint! {
    GetMcpClientConfigs, "get_mcp_client_configs", get_mcp_client_configs_request(headers);
    /// 根据明文令牌生成各客户端配置片段（含 syntect 高亮 HTML）。仅 admin。
    pub async fn get_mcp_client_configs(token: String) -> Result<McpClientConfigs, ApiError> {
        let _admin = crate::api::auth::admin_user_request(headers).await?;
        Ok(render_client_configs(&token).await)
    }
}

#[cfg(feature = "server")]
pub(crate) async fn render_client_configs(token: &str) -> McpClientConfigs {
    let base_url = crate::api::settings::runtime_security_settings()
        .await
        .app_base_url;
    let base_url = if base_url.trim().is_empty() {
        crate::mcp::config::base_url_from_env()
    } else {
        base_url
    };
    let c = crate::mcp::config::generate_client_configs(&base_url, token);
    let entries: [(&str, String, &str); 8] = [
        (
            "Oh-My-Pi（项目根 .mcp.json / ~/.omp/agent/mcp.json 或 ~/.mcp.json）",
            c.omp_json,
            "json",
        ),
        (
            "Codex（追加到 ~/.codex/config.toml 或项目根 .codex/config.toml）",
            c.codex_toml,
            "toml",
        ),
        (
            "OpenCode（~/.config/opencode/opencode.json 或项目根 opencode.json）",
            c.opencode_json,
            "json",
        ),
        (
            "Claude Code（.mcp.json / ~/.claude.json）",
            c.claude_code_json,
            "json",
        ),
        ("Cursor（~/.cursor/mcp.json）", c.cursor_json, "json"),
        ("Cline（cline_mcp_settings.json）", c.cline_json, "json"),
        ("通用（单 server entry）", c.generic_json, "json"),
        ("Claude Code CLI", c.claude_cli, "bash"),
    ];
    let snippets = entries
        .into_iter()
        .map(|(title, content, lang)| McpConfigSnippet {
            title: title.to_string(),
            content_html: highlight_code(&content, Some(lang)),
            content,
        })
        .collect();
    McpClientConfigs {
        agent_prompt: c.agent_prompt,
        snippets,
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn agent_prompt_preserves_client_config_when_decoded() {
        let configs = crate::mcp::config::generate_client_configs(
            "https://example.com/",
            "ygg_fixture_\"quoted\\token\n",
        );
        for (title, content) in [
            ("Codex（~/.codex/config.toml）", configs.codex_toml),
            ("Oh-My-Pi（~/.omp/agent/mcp.json）", configs.omp_json),
        ] {
            let snippet = McpConfigSnippet {
                title: title.into(),
                content: content.clone(),
                content_html: String::new(),
            };
            let prompt = snippet.agent_prompt();
            assert!(!prompt.contains(['\n', '\r']));
            assert!(prompt.contains(title));
            let encoded = prompt
                .split_once("（请先解码字符串，再按原生格式合并）：")
                .unwrap()
                .1;
            let decoded = serde_json::Deserializer::from_str(encoded)
                .into_iter::<String>()
                .next()
                .unwrap()
                .unwrap();
            assert_eq!(decoded, content);
            assert!(prompt.contains("保留其他服务和设置"));
            assert!(prompt.contains("已有同名服务则更新而不重复添加"));
        }
    }

    #[test]
    fn lifetime_expiry_and_serde() {
        let now = chrono::Utc::now();
        let d1 = TokenLifetime::Days1.expires_at().unwrap();
        let d7 = TokenLifetime::Days7.expires_at().unwrap();
        assert!(d1 > now && d7 > d1);
        let delta = (d7 - d1).num_seconds() as f64 / 86400.0;
        assert!((5.9..6.1).contains(&delta));
        assert!(TokenLifetime::Never.expires_at().is_none());

        let json = serde_json::to_string(&TokenLifetime::Days30).unwrap();
        assert_eq!(json, "\"days30\"");
        assert_eq!(
            serde_json::from_str::<TokenLifetime>(&json).unwrap(),
            TokenLifetime::Days30
        );
    }
}
