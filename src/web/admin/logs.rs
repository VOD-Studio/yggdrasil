//! 日志历史由模板输出，实时流继续通过独立 SSE 端点。

use askama::Template;
use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::Deserialize;

use crate::api::{admin_stats, logs};
use crate::components::admin_layout::AdminPage;
use crate::models::log::LogEntry;
use crate::models::user::SessionUser;
use crate::static_assets;
use crate::utils::time::{hms_millis, to_local};
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

const LEVELS: [&str; 5] = logs::VALID_LEVELS;
const PAGE_SIZE: i32 = 200;

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Logs);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (entries, targets, counts) = tokio::join!(
        LogsView::load(
            LEVELS[..3].iter().map(|&level| level.to_owned()).collect(),
            None,
            None,
            None
        ),
        logs::load_targets(),
        admin_stats::load_admin_nav_counts(),
    );
    let targets = targets.unwrap_or_default();
    let targets = std::iter::once(("", "全部 target"))
        .chain(
            targets
                .iter()
                .map(|target| (target.as_str(), target.as_str())),
        )
        .collect();
    render(&LogsDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Logs, Some(&user), counts.ok()),
        entries,
        targets,
        levels: LEVELS,
        script: static_assets::url(static_assets::ADMIN_LOGS_JS),
    })
}

#[derive(Deserialize)]
pub(super) struct HistoryQuery {
    levels: Option<String>,
    target: Option<String>,
    q: Option<String>,
    before: Option<i64>,
}

pub(super) async fn fragment(
    user: Option<Extension<SessionUser>>,
    Query(query): Query<HistoryQuery>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let levels = query
        .levels
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .filter(|level| !level.is_empty())
        .map(str::to_owned)
        .collect();
    render(&LogsView::load(levels, query.target, query.q, query.before).await)
}

#[derive(Template)]
#[template(path = "admin/logs/admin_logs.html")]
struct LogsDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    entries: LogsView,
    targets: Vec<(&'a str, &'a str)>,
    levels: [&'static str; 5],
    script: String,
}

#[derive(Template)]
#[template(path = "admin/logs/admin_logs_rows.html")]
struct LogsView {
    entries: Vec<LogEntry>,
    cursor: Option<i64>,
    dropped: u64,
    failed: bool,
}

impl LogsView {
    async fn load(
        levels: Vec<String>,
        target: Option<String>,
        query: Option<String>,
        before: Option<i64>,
    ) -> Self {
        match logs::load_history(levels, target, query, before, PAGE_SIZE).await {
            Ok(page) => Self {
                entries: page.entries.into_iter().rev().collect(),
                cursor: page.next_cursor,
                dropped: page.dropped,
                failed: false,
            },
            Err(_) => Self {
                entries: Vec::new(),
                cursor: None,
                dropped: 0,
                failed: true,
            },
        }
    }

    fn clock(&self, entry: &LogEntry) -> String {
        hms_millis(&to_local(entry.ts))
    }
}
