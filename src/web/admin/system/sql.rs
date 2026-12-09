use askama::Template;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use crate::api::database::sql_console::{execute_sql_request, ExecuteSqlOpts, SqlResult};
use crate::utils::error::error_reason;
use crate::web::render;

#[derive(Deserialize)]
pub(in crate::web::admin) struct SqlInput {
    sql: String,
    opts: ExecuteSqlOpts,
}

pub(in crate::web::admin) async fn execute(
    headers: HeaderMap,
    Json(request): Json<SqlInput>,
) -> Response {
    match execute_sql_request(Some(&headers), request.sql, request.opts).await {
        Ok(result) => render(&SqlOutput { result }),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            error_reason(&error).unwrap_or_else(|| "执行失败，请稍后再试".into()),
        )
            .into_response(),
    }
}

#[derive(Template)]
#[template(path = "admin/system/admin_system_sql_result.html")]
struct SqlOutput {
    result: SqlResult,
}

impl SqlOutput {
    fn is_select(&self) -> bool {
        self.result
            .statement_type
            .to_ascii_uppercase()
            .contains("SELECT")
    }
}
