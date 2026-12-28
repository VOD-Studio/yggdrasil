//! SQL 控制台执行（全读写 + 4 道护栏）。
//!
//! 护栏：
//! 1. 高危语句闸门：`DROP DATABASE`/`DROP SCHEMA`（字符串预检）绝禁；
//!    `DROP`/`TRUNCATE`/`ALTER` 需 `confirm_dangerous`。
//! 2. 无 WHERE 拦截：`UPDATE`/`DELETE` 无 `selection` 拒绝。
//! 3. 查询超时上限：复用 `STATEMENT_TIMEOUT_SECS`（pool 层已注入 GUC）。
//! 4. 前端二次确认（前端实现）。
//!
//! 默认禁止多语句（`allow_multi` 放开）。

use crate::api::error::ApiError;
use serde::{Deserialize, Serialize};

use crate::api::database::read_only::{executed_statements, is_read_only_statement};
use crate::api::error::AppError;
use crate::db::pool::get_conn;
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

#[derive(Deserialize, Serialize, Debug, Clone, Copy)]
pub struct ExecuteSqlOpts {
    /// 是否允许多语句（`;` 分隔），默认 false。
    pub allow_multi: bool,
    /// 是否勾选「我了解后果」（放开 DROP/TRUNCATE/ALTER 等高危）。
    pub confirm_dangerous: bool,
    /// 是否带 EXPLAIN 执行计划。
    pub with_explain: bool,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct SqlResult {
    pub columns: Vec<String>,
    /// 每格用 JSON 表示（text/int/timestamp/bool/null）。
    pub rows: Vec<Vec<serde_json::Value>>,
    pub affected_rows: u64,
    pub elapsed_ms: u64,
    /// 语句类型（来自 AST，如 "Select"/"Update"/"CreateTable"）。
    pub statement_type: String,
    pub explain: Option<String>,
    /// SQL 已解析但执行失败时的脱敏/截断错误文本（admin-only 控制台可见）。
    pub error: Option<String>,
    /// 是否因 500 行上限截断。
    pub truncated: bool,
}

// 以下常量/枚举仅被 server function 体引用（WASM 构建里 server fn 体被 cfg 剥掉，
// 故这些符号也需 gate，否则非 server 构建会报 dead_code）。

/// 结果行数上限（超出截断 + 提示）。
const MAX_ROWS: usize = 500;

/// 绝对禁止的语句关键词（字符串预检，sqlparser 无 ObjectType::Database/Schema）。
/// 命中即拒，不可放行。
///
/// 注意：这里存的是「关键字序列」，由 [`is_absolutely_forbidden`] 做 token 级
/// 匹配——而非原始 `contains()` 子串。这样 `DROP   DATABASE`（多空格）、
/// `DROP\tDATABASE`、`DROP\nDATABASE` 等绕过单空格子串的写法都能命中。
/// 关键背景：sqlparser 的 PostgreSqlDialect 无法解析 DROP/CREATE DATABASE，
/// 这类语句【没有 AST 兜底】，字符串预检是唯一防线，故必须 token 级鲁棒。
const ABSOLUTELY_FORBIDDEN: &[&[&str]] = &[
    &["drop", "database"],
    &["drop", "schema"],
    &["create", "database"],
];

/// 护栏 1 的字符串预检（token 序列匹配）。
///
/// 把 SQL 按空白拆成 token（小写、去逗号/分号尾缀），再扫描是否出现
/// `ABSOLUTELY_FORBIDDEN` 里任一连续关键字序列。返回命中的序列描述供报错。
///
/// 用 token 序列而非 `contains()` 是为了拦多空格/制表符/换行绕过——
/// `drop   database` 在子串匹配下漏，在 token 序列下命中。
fn is_absolutely_forbidden(sql: &str) -> Option<&'static str> {
    // 规范化：小写 + 按任意空白拆分 + 去掉 token 尾部的 , ; ( )
    let lowered = sql.to_lowercase();
    let tokens: Vec<&str> = lowered
        .split_whitespace()
        .map(|t| t.trim_end_matches([',', ';', '(', ')']))
        .collect();
    for forbidden in ABSOLUTELY_FORBIDDEN {
        // 在 token 流里滑窗查连续序列
        for window in tokens.windows(forbidden.len()) {
            if window == *forbidden {
                return Some(match forbidden {
                    ["drop", "database"] => "DROP DATABASE",
                    ["drop", "schema"] => "DROP SCHEMA",
                    ["create", "database"] => "CREATE DATABASE",
                    _ => "未知高危操作",
                });
            }
        }
    }
    None
}

/// 护栏检查返回值。
#[derive(Debug)]
enum GuardResult {
    Allowed,
    /// 需 confirm_dangerous 才放行。
    NeedsConfirm,
    /// 不可放行（附带原因）。
    Forbidden(String),
}

/// 护栏 1+2：sqlparser 解析后遍历 AST，检查高危语句与无 WHERE 的 UPDATE/DELETE。
///
/// 逐条检查语句本身及其内部会被执行的语句（`EXPLAIN ANALYZE` 内层、WITH 中的
/// INSERT/UPDATE/DELETE），防止包一层就绕过护栏。
fn check_guards(asts: &[sqlparser::ast::Statement], confirm_dangerous: bool) -> GuardResult {
    use sqlparser::ast::{ObjectType, Statement};

    for stmt in asts.iter().flat_map(executed_statements) {
        match stmt {
            // 护栏 1（绝禁）：DROP SCHEMA 和 DROP DATABASE 永远禁止。
            // 这里在 AST 层结构性禁止，防 SQL 注释/空白绕过字符串预检。
            Statement::Drop {
                object_type: ObjectType::Schema,
                ..
            } => {
                return GuardResult::Forbidden("禁止 DROP SCHEMA".to_string());
            }
            Statement::Drop {
                object_type: ObjectType::Database,
                ..
            } => {
                return GuardResult::Forbidden("禁止 DROP DATABASE".to_string());
            }
            // 护栏 1（绝禁）：CREATE DATABASE 永远禁止。sqlparser 能解析它，
            // 故在 AST 层补上结构禁止——这是字符串预检之外的第二道防线，
            // 防多空格/注释绕过 is_absolutely_forbidden 的 token 匹配。
            Statement::CreateDatabase { .. } => {
                return GuardResult::Forbidden("禁止 CREATE DATABASE".to_string());
            }
            // 护栏 1：需确认的高危语句（各类 DROP/TRUNCATE/ALTER/MERGE/COPY/权限变更/过程调用）
            Statement::Drop { .. }
            | Statement::DropFunction(_)
            | Statement::DropTrigger(_)
            | Statement::DropExtension(_)
            | Statement::DropDomain(_)
            | Statement::DropPolicy(_)
            | Statement::DropRule(_)
            | Statement::DropProcedure { .. }
            | Statement::DropSecret { .. }
            | Statement::DropOperator(_)
            | Statement::DropOperatorFamily(_)
            | Statement::DropOperatorClass(_)
            | Statement::Truncate(_)
            | Statement::AlterTable(_)
            | Statement::AlterSchema(_)
            | Statement::AlterIndex { .. }
            | Statement::AlterView(_)
            | Statement::AlterFunction(_)
            | Statement::AlterType(_)
            | Statement::AlterCollation(_)
            | Statement::AlterOperator(_)
            | Statement::AlterOperatorFamily(_)
            | Statement::AlterOperatorClass(_)
            | Statement::AlterTextSearch(_)
            | Statement::AlterRole { .. }
            | Statement::AlterUser(_)
            | Statement::AlterPolicy(_)
            | Statement::AlterTrigger(_)
            | Statement::AlterDefaultPrivileges(_)
            | Statement::Merge(_)
            | Statement::Copy { .. }
            | Statement::Grant(_)
            | Statement::GrantRole(_)
            | Statement::Revoke(_)
            | Statement::RevokeRole(_)
            | Statement::Call(_)
            | Statement::Execute { .. } => {
                if !confirm_dangerous {
                    return GuardResult::NeedsConfirm;
                }
            }
            // 护栏 2：UPDATE 无 WHERE
            Statement::Update(sqlparser::ast::Update {
                selection: None, ..
            }) => {
                return GuardResult::Forbidden(
                    "UPDATE 缺少 WHERE 子句，将影响全表。请加 WHERE 条件。".to_string(),
                );
            }
            // 护栏 2：DELETE 无 WHERE
            Statement::Delete(sqlparser::ast::Delete {
                selection: None, ..
            }) => {
                return GuardResult::Forbidden(
                    "DELETE 缺少 WHERE 子句，将影响全表。请加 WHERE 条件。".to_string(),
                );
            }
            _ => {}
        }
    }
    GuardResult::Allowed
}

/// 提取语句类型名（AST 变体名，如 "Select"/"Insert"/"Update"）。
fn statement_type_name(stmt: &sqlparser::ast::Statement) -> String {
    use sqlparser::ast::Statement;
    let name = match stmt {
        Statement::Query(_) => "Select",
        Statement::Insert(_) => "Insert",
        Statement::Update(_) => "Update",
        Statement::Delete(_) => "Delete",
        Statement::CreateTable { .. } => "CreateTable",
        Statement::AlterTable { .. } => "AlterTable",
        Statement::Drop { .. } => "Drop",
        Statement::Truncate { .. } => "Truncate",
        Statement::Explain { .. } => "Explain",
        _ => "Other",
    };
    name.to_string()
}

/// 判断语句是否只读（无副作用的查询 / 非 ANALYZE 的 EXPLAIN / SHOW 系列）。
///
/// 查询与 EXPLAIN 的判定与数据导出共用 [`is_read_only_statement`]：
/// `EXPLAIN ANALYZE <DML>`、data-modifying CTE、`SELECT INTO`、行锁查询都算写。
fn is_read_only(stmt: &sqlparser::ast::Statement) -> bool {
    use sqlparser::ast::Statement;
    is_read_only_statement(stmt)
        || matches!(
            stmt,
            // SHOW 系列只读取元数据/配置参数，不会写入业务表。
            Statement::ShowVariable { .. }
                | Statement::ShowVariables { .. }
                | Statement::ShowStatus { .. }
                | Statement::ShowCreate { .. }
                | Statement::ShowColumns { .. }
                | Statement::ShowCatalogs { .. }
                | Statement::ShowDatabases { .. }
                | Statement::ShowProcessList { .. }
                | Statement::ShowSchemas { .. }
                | Statement::ShowCharset(_)
                | Statement::ShowObjects(_)
                | Statement::ShowTables { .. }
                | Statement::ShowViews { .. }
                | Statement::ShowFunctions { .. }
                | Statement::ShowCollation { .. }
        )
}

/// 判断一组语句中是否含有写操作（非只读语句）。
///
/// SQL 控制台执行写操作（INSERT/UPDATE/DELETE/TRUNCATE/ALTER/DROP 等）可能直改
/// posts/comments/tags 等业务表，绕过 server function 的正常缓存失效路径。
/// 抽成纯函数便于单测「哪些语句集合应触发兜底失效」。
fn writes_affect_cache(stmts: &[sqlparser::ast::Statement]) -> bool {
    stmts.iter().any(|s| !is_read_only(s))
}

fn col_json<'a, T: tokio_postgres::types::FromSql<'a> + serde::Serialize>(
    row: &'a tokio_postgres::Row,
    idx: usize,
) -> serde_json::Value {
    row.try_get::<_, Option<T>>(idx)
        .ok()
        .flatten()
        .map(|v| serde_json::json!(v))
        .unwrap_or(serde_json::Value::Null)
}

/// PostgreSQL `json`/`jsonb` 列原始解码器（不依赖 tokio-postgres 的 serde_json feature）。
struct PgJson(serde_json::Value);

impl<'a> tokio_postgres::types::FromSql<'a> for PgJson {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let payload = if *ty == tokio_postgres::types::Type::JSONB {
            if raw.first() != Some(&1) {
                return Err("unsupported jsonb binary version".into());
            }
            &raw[1..]
        } else {
            raw
        };
        Ok(Self(serde_json::from_slice(payload)?))
    }

    fn accepts(ty: &tokio_postgres::types::Type) -> bool {
        matches!(
            *ty,
            tokio_postgres::types::Type::JSON | tokio_postgres::types::Type::JSONB
        )
    }
}

/// PostgreSQL `numeric` 二进制格式解码为无损十进制字符串。
struct PgNumeric(String);

fn decode_pg_numeric(raw: &[u8]) -> Result<String, &'static str> {
    if raw.len() < 8 {
        return Err("numeric payload too short");
    }
    let ndigits = u16::from_be_bytes([raw[0], raw[1]]) as usize;
    let weight = i16::from_be_bytes([raw[2], raw[3]]);
    let sign = u16::from_be_bytes([raw[4], raw[5]]);
    let dscale = u16::from_be_bytes([raw[6], raw[7]]) as usize;
    if raw.len() != 8 + ndigits * 2 {
        return Err("numeric length mismatch");
    }
    match sign {
        0xC000 => return Ok("NaN".to_string()),
        0xD000 => return Ok("Infinity".to_string()),
        0xF000 => return Ok("-Infinity".to_string()),
        0x0000 | 0x4000 => {}
        _ => return Err("unknown numeric sign"),
    }
    let digits: Vec<u16> = (0..ndigits)
        .map(|i| u16::from_be_bytes([raw[8 + i * 2], raw[9 + i * 2]]))
        .collect();

    let mut out = String::new();
    if sign == 0x4000 {
        out.push('-');
    }
    if weight < 0 || digits.is_empty() {
        out.push('0');
    } else {
        for idx in 0..=(weight as usize) {
            let d = digits.get(idx).copied().unwrap_or(0);
            if idx == 0 {
                out.push_str(&d.to_string());
            } else {
                out.push_str(&format!("{d:04}"));
            }
        }
    }
    if dscale > 0 {
        out.push('.');
        let mut frac = String::with_capacity(dscale + 4);
        if weight < -1 {
            let leading_zero_groups = (-(weight as i32) - 1) as usize;
            for _ in 0..leading_zero_groups {
                if frac.len() >= dscale {
                    break;
                }
                frac.push_str("0000");
            }
        }
        let frac_start = if weight < 0 {
            0
        } else {
            (weight as usize).saturating_add(1)
        };
        for &d in digits.get(frac_start..).unwrap_or(&[]) {
            if frac.len() >= dscale {
                break;
            }
            frac.push_str(&format!("{d:04}"));
        }
        while frac.len() < dscale {
            frac.push('0');
        }
        frac.truncate(dscale);
        out.push_str(&frac);
    }
    Ok(out)
}

impl<'a> tokio_postgres::types::FromSql<'a> for PgNumeric {
    fn from_sql(
        _ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        decode_pg_numeric(raw).map(Self).map_err(Into::into)
    }

    fn accepts(ty: &tokio_postgres::types::Type) -> bool {
        *ty == tokio_postgres::types::Type::NUMERIC
    }
}

/// 兜底解码器：对枚举或未知类型按 UTF-8 文本读取，非 UTF-8 二进制则按十六进制展示，
/// 避免 SQL 控制台把合法非 NULL 值静默显示为 `null`。
struct PgFallback(String);

impl<'a> tokio_postgres::types::FromSql<'a> for PgFallback {
    fn from_sql(
        _ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        match std::str::from_utf8(raw) {
            Ok(s) => Ok(Self(s.to_string())),
            Err(_) => Ok(Self(format!("\\x{}", hex::encode(raw)))),
        }
    }

    fn accepts(_ty: &tokio_postgres::types::Type) -> bool {
        true
    }
}

/// 把一列的值转成 JSON（按 PG 类型名分发）。
fn col_to_json(row: &tokio_postgres::Row, idx: usize) -> serde_json::Value {
    match row
        .columns()
        .get(idx)
        .map(|c| c.type_().name())
        .unwrap_or("")
    {
        "int2" => col_json::<i16>(row, idx),
        "int4" => col_json::<i32>(row, idx),
        "int8" => col_json::<i64>(row, idx),
        "oid" => col_json::<u32>(row, idx),
        "float4" => col_json::<f32>(row, idx),
        "float8" => col_json::<f64>(row, idx),
        "bool" => col_json::<bool>(row, idx),
        "timestamptz" => col_json::<chrono::DateTime<chrono::Utc>>(row, idx),
        "timestamp" => col_json::<chrono::NaiveDateTime>(row, idx),
        "date" => col_json::<chrono::NaiveDate>(row, idx),
        "time" => col_json::<chrono::NaiveTime>(row, idx),
        "uuid" => row
            .try_get::<_, Option<uuid::Uuid>>(idx)
            .ok()
            .flatten()
            .map(|u| serde_json::Value::String(u.to_string()))
            .unwrap_or(serde_json::Value::Null),
        "bytea" => row
            .try_get::<_, Option<Vec<u8>>>(idx)
            .ok()
            .flatten()
            .map(|bytes| serde_json::Value::String(format!("\\x{}", hex::encode(bytes))))
            .unwrap_or(serde_json::Value::Null),
        "json" | "jsonb" => row
            .try_get::<_, Option<PgJson>>(idx)
            .ok()
            .flatten()
            .map(|j| j.0)
            .unwrap_or(serde_json::Value::Null),
        "numeric" => row
            .try_get::<_, Option<PgNumeric>>(idx)
            .ok()
            .flatten()
            .map(|n| serde_json::Value::String(n.0))
            .unwrap_or(serde_json::Value::Null),
        "_text" | "_varchar" | "_bpchar" | "_name" => col_json::<Vec<Option<String>>>(row, idx),
        "_int4" => col_json::<Vec<Option<i32>>>(row, idx),
        "_int8" => col_json::<Vec<Option<i64>>>(row, idx),
        "_bool" => col_json::<Vec<Option<bool>>>(row, idx),
        "_uuid" => row
            .try_get::<_, Option<Vec<Option<uuid::Uuid>>>>(idx)
            .ok()
            .flatten()
            .map(|items| {
                serde_json::Value::Array(
                    items
                        .into_iter()
                        .map(|item| {
                            item.map(|u| serde_json::Value::String(u.to_string()))
                                .unwrap_or(serde_json::Value::Null)
                        })
                        .collect(),
                )
            })
            .unwrap_or(serde_json::Value::Null),
        _ => match row.try_get::<_, Option<String>>(idx) {
            Ok(Some(s)) => serde_json::Value::String(s),
            Ok(None) => serde_json::Value::Null,
            Err(_) => row
                .try_get::<_, Option<PgFallback>>(idx)
                .ok()
                .flatten()
                .map(|v| serde_json::Value::String(v.0))
                .unwrap_or(serde_json::Value::Null),
        },
    }
}

/// 执行 SQL（全读写，管理员）。护栏见模块文档。
pub(crate) async fn execute_sql_request(
    headers: Option<&http::HeaderMap>,
    sql: String,
    opts: ExecuteSqlOpts,
) -> Result<SqlResult, ApiError> {
    let _user = crate::api::auth::admin_user_request(headers).await?;

    // 护栏 1（绝禁）：token 序列预检（防多空格绕过）
    if let Some(name) = is_absolutely_forbidden(&sql) {
        return Err(AppError::BadRequest(format!("禁止的操作：{}", name)).into());
    }

    let asts = Parser::parse_sql(&PostgreSqlDialect {}, &sql)
        .map_err(|e| AppError::BadRequest(format!("SQL 解析失败：{e}")))?;
    if asts.is_empty() {
        return Err(AppError::BadRequest("空的 SQL 语句".into()).into());
    }

    if asts.len() > 1 && !opts.allow_multi {
        return Err(
            AppError::BadRequest("检测到多条语句，请勾选「允许多语句」后再执行".into()).into(),
        );
    }

    // 护栏 1+2：AST 检查
    match check_guards(&asts, opts.confirm_dangerous) {
        GuardResult::Forbidden(msg) => return Err(AppError::BadRequest(msg).into()),
        GuardResult::NeedsConfirm => {
            return Err(AppError::BadRequest(
                "高危操作（DROP/TRUNCATE/ALTER），需勾选「我了解后果」".into(),
            )
            .into());
        }
        GuardResult::Allowed => {}
    }

    let client = get_conn().await.map_err(AppError::db_conn)?;

    // 逐条执行 AST 重序列化结果，确保执行语句与护栏检查完全一致。
    let mut last_result = SqlResult::default();
    for stmt in &asts {
        let stmt_sql = stmt.to_string();
        last_result = execute_one(&client, stmt, &stmt_sql, opts.with_explain).await?;
        if last_result.error.is_some() {
            break;
        }
    }
    // 含写语句时全量兜底失效缓存，避免控制台直改业务表后读到陈旧数据。
    if writes_affect_cache(&asts) {
        crate::cache::invalidate_all_post_caches();
        crate::cache::invalidate_all_comments();
        crate::ssr_cache::invalidate_ssr_all_public();
    }
    Ok(last_result)
}

/// 执行单条语句，返回结果。
///
/// `stmt_sql` 必须是 `stmt` 重序列化后的**单条**语句 SQL（不含其他语句），
/// 保证护栏检查的 AST 与实际执行的语句一致。
/// 把 admin-only SQL 执行错误限制在可控长度，避免异常文本撑大 server function 响应。
fn format_sql_error(error: impl std::fmt::Display) -> String {
    error.to_string().chars().take(2_000).collect()
}

async fn execute_one(
    client: &deadpool_postgres::Object,
    stmt: &sqlparser::ast::Statement,
    stmt_sql: &str,
    with_explain: bool,
) -> Result<SqlResult, ApiError> {
    let started = std::time::Instant::now();
    let statement_type = statement_type_name(stmt);
    let read_only = is_read_only(stmt);
    // 只有查询（SELECT/VALUES/WITH…）是表表达式，能加 EXPLAIN 前缀或包成子查询；
    // SHOW / EXPLAIN 只能原样执行，`EXPLAIN EXPLAIN …`、`FROM (SHOW …)` 都是语法错误。
    let is_query = matches!(stmt, sqlparser::ast::Statement::Query(_));
    let stmt_sql = stmt_sql.trim_end_matches(';');
    let err_result = |statement_type: String, error: tokio_postgres::Error| {
        Ok(SqlResult {
            statement_type,
            error: Some(format_sql_error(error)),
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        })
    };

    if with_explain && read_only && is_query {
        let explain_sql = format!("EXPLAIN {stmt_sql}");
        let rows = match client.query(&explain_sql, &[]).await {
            Ok(rows) => rows,
            Err(error) => return err_result(statement_type, error),
        };
        let explain = rows
            .iter()
            .filter_map(|r| r.try_get::<_, String>(0).ok())
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(SqlResult {
            statement_type,
            explain: Some(explain),
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        });
    }

    if read_only {
        // 查询包成子查询并追加 LIMIT MAX_ROWS+1 防止大表物化；+1 行供截断检测。
        let limited_sql = if is_query {
            format!("SELECT * FROM ({stmt_sql}) AS q LIMIT {}", MAX_ROWS + 1)
        } else {
            stmt_sql.to_string()
        };
        let rows = match client.query(&limited_sql, &[]).await {
            Ok(rows) => rows,
            Err(error) => return err_result(statement_type, error),
        };
        let columns: Vec<String> = rows
            .first()
            .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
            .unwrap_or_default();
        let mut data: Vec<Vec<serde_json::Value>> = Vec::new();
        let mut truncated = false;
        for r in &rows {
            if data.len() >= MAX_ROWS {
                truncated = true;
                break;
            }
            let row: Vec<serde_json::Value> = (0..r.len()).map(|i| col_to_json(r, i)).collect();
            data.push(row);
        }
        Ok(SqlResult {
            columns,
            rows: data,
            truncated,
            statement_type,
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        })
    } else {
        let affected = match client.execute(stmt_sql, &[]).await {
            Ok(affected) => affected,
            Err(error) => return err_result(statement_type, error),
        };
        Ok(SqlResult {
            affected_rows: affected,
            statement_type,
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(sql: &str) -> Vec<sqlparser::ast::Statement> {
        Parser::parse_sql(&PostgreSqlDialect {}, sql).unwrap_or_default()
    }

    #[test]
    fn precheck_matches_forbidden_sequences_and_ignores_benign() {
        assert_eq!(
            ABSOLUTELY_FORBIDDEN,
            &[
                &["drop", "database"],
                &["drop", "schema"],
                &["create", "database"],
            ]
        );
        for (sql, expected) in [
            ("DROP DATABASE yggdrasil", Some("DROP DATABASE")),
            ("drop schema public", Some("DROP SCHEMA")),
            ("CREATE DATABASE evil", Some("CREATE DATABASE")),
            ("Drop Database x", Some("DROP DATABASE")),
            ("DROP   DATABASE x", Some("DROP DATABASE")),
            ("drop\tdatabase\tx", Some("DROP DATABASE")),
            ("DROP\nDATABASE\nx", Some("DROP DATABASE")),
            ("DROP\t\tDATABASE x;", Some("DROP DATABASE")),
            ("SELECT * FROM users", None),
            ("DROP TABLE old_logs", None),
            ("CREATE TABLE t (id int)", None),
            ("DELETE FROM t WHERE id = 1", None),
            ("CREATE INDEX idx ON t (col)", None),
        ] {
            assert_eq!(is_absolutely_forbidden(sql), expected, "sql: {sql:?}");
        }
    }

    #[test]
    fn database_ddl_is_blocked_at_both_string_and_ast_layers() {
        for sql in ["CREATE DATABASE x", "DROP DATABASE x"] {
            assert!(is_absolutely_forbidden(sql).is_some(), "{sql}");
            let asts = parse(sql);
            assert!(!asts.is_empty(), "{sql} 应可被 sqlparser 解析");
            assert!(matches!(
                check_guards(&asts, true),
                GuardResult::Forbidden(_)
            ));
        }
    }

    #[test]
    fn check_guards_enforces_dangerous_and_where_rules() {
        // (sql, confirm_dangerous, expected_variant_and_substring)
        enum Expect {
            Allowed,
            NeedsConfirm,
            Forbidden(&'static str),
        }
        for (sql, confirm, expect) in [
            ("DROP SCHEMA public", false, Expect::Forbidden("SCHEMA")),
            ("DROP SCHEMA public", true, Expect::Forbidden("SCHEMA")),
            ("DROP TABLE old_logs", false, Expect::NeedsConfirm),
            ("DROP TABLE old_logs", true, Expect::Allowed),
            ("TRUNCATE TABLE sessions", false, Expect::NeedsConfirm),
            (
                "ALTER TABLE posts ADD COLUMN foo text",
                false,
                Expect::NeedsConfirm,
            ),
            (
                "ALTER TABLE posts ADD COLUMN foo text",
                true,
                Expect::Allowed,
            ),
            (
                "UPDATE posts SET title = 'x'",
                true,
                Expect::Forbidden("WHERE"),
            ),
            ("DELETE FROM posts", true, Expect::Forbidden("WHERE")),
            (
                "UPDATE posts SET title = 'x' WHERE id = 1",
                false,
                Expect::Allowed,
            ),
            ("DELETE FROM posts WHERE id = 1", false, Expect::Allowed),
            ("SELECT * FROM posts", false, Expect::Allowed),
            (
                "INSERT INTO posts (title) VALUES ('x')",
                false,
                Expect::Allowed,
            ),
            ("CREATE TABLE t (id int)", false, Expect::Allowed),
            (
                "SELECT 1; DELETE FROM posts",
                false,
                Expect::Forbidden("WHERE"),
            ),
            ("DROP TABLE a; SELECT 1", false, Expect::NeedsConfirm),
            (
                "EXPLAIN ANALYZE DELETE FROM posts",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "EXPLAIN (ANALYZE) UPDATE posts SET title = 'x'",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "WITH d AS (DELETE FROM posts RETURNING *) SELECT * FROM d",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "WITH x AS (SELECT 1) DELETE FROM posts",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "INSERT INTO logs WITH d AS (DELETE FROM posts RETURNING id) SELECT id FROM d",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "CREATE TABLE t AS WITH d AS (DELETE FROM posts RETURNING id) SELECT id FROM d",
                true,
                Expect::Forbidden("WHERE"),
            ),
            (
                "COPY (WITH d AS (DELETE FROM posts RETURNING id) SELECT id FROM d) TO STDOUT",
                true,
                Expect::Forbidden("WHERE"),
            ),
            ("DROP FUNCTION my_fn()", false, Expect::NeedsConfirm),
            ("DROP FUNCTION my_fn()", true, Expect::Allowed),
            ("DROP TRIGGER tg ON posts", false, Expect::NeedsConfirm),
            ("DROP EXTENSION pg_trgm", false, Expect::NeedsConfirm),
            (
                "ALTER ROLE yggdrasil NOSUPERUSER",
                false,
                Expect::NeedsConfirm,
            ),
            ("ALTER VIEW v RENAME TO v2", false, Expect::NeedsConfirm),
            (
                "MERGE INTO posts p USING src s ON p.id = s.id WHEN MATCHED THEN DELETE",
                false,
                Expect::NeedsConfirm,
            ),
            ("COPY posts FROM '/tmp/x'", false, Expect::NeedsConfirm),
        ] {
            let result = check_guards(&parse(sql), confirm);
            match (result, expect) {
                (GuardResult::Allowed, Expect::Allowed)
                | (GuardResult::NeedsConfirm, Expect::NeedsConfirm) => {}
                (GuardResult::Forbidden(msg), Expect::Forbidden(needle)) => {
                    assert!(msg.contains(needle), "{sql}: {msg}");
                }
                (got, _) => panic!("{sql} (confirm={confirm}) got {got:?}"),
            }
        }
    }

    #[test]
    fn statement_classification_and_cache_invalidation() {
        for (sql, expected) in [
            ("SELECT 1", "Select"),
            ("INSERT INTO t (a) VALUES (1)", "Insert"),
            ("UPDATE t SET a = 1 WHERE id = 1", "Update"),
            ("DELETE FROM t WHERE id = 1", "Delete"),
            ("CREATE TABLE t (id int)", "CreateTable"),
            ("ALTER TABLE t ADD COLUMN x int", "AlterTable"),
            ("DROP TABLE t", "Drop"),
            ("TRUNCATE t", "Truncate"),
        ] {
            assert_eq!(statement_type_name(&parse(sql)[0]), expected, "{sql}");
        }

        for (sql, read_only) in [
            ("SELECT 1", true),
            ("EXPLAIN SELECT 1", true),
            ("SHOW search_path", true),
            ("UPDATE t SET a = 1 WHERE id = 1", false),
            ("DELETE FROM t WHERE id = 1", false),
            ("INSERT INTO t (a) VALUES (1)", false),
        ] {
            assert_eq!(is_read_only(&parse(sql)[0]), read_only, "{sql}");
        }

        for (sql, affects) in [
            ("UPDATE posts SET deleted_at = NOW() WHERE id = 648", true),
            ("DELETE FROM posts WHERE id = 648", true),
            ("INSERT INTO posts (title) VALUES ('x')", true),
            ("TRUNCATE posts", true),
            ("ALTER TABLE posts ADD COLUMN x int", true),
            ("DROP TABLE posts", true),
            ("EXPLAIN ANALYZE DELETE FROM posts WHERE id = 648", true),
            (
                "EXPLAIN (ANALYZE) UPDATE posts SET title = 'x' WHERE id = 648",
                true,
            ),
            (
                "WITH d AS (DELETE FROM posts WHERE id = 648 RETURNING *) SELECT * FROM d",
                true,
            ),
            ("SELECT * INTO posts_copy FROM posts", true),
            (
                "SELECT 1; UPDATE posts SET deleted_at = NULL WHERE id = 648",
                true,
            ),
            ("SELECT 1", false),
            ("EXPLAIN SELECT * FROM posts", false),
            ("SELECT id FROM posts WHERE id = 1", false),
        ] {
            assert_eq!(writes_affect_cache(&parse(sql)), affects, "{sql:?}");
        }
    }

    #[test]
    fn format_sql_error_truncates_long_messages() {
        let message = format_sql_error("x".repeat(2_500));
        assert_eq!(message.chars().count(), 2_000);
    }

    #[test]
    fn pg_json_and_numeric_decoders_handle_binary_formats() {
        use tokio_postgres::types::{FromSql, Type};

        let json_val = PgJson::from_sql(&Type::JSON, br#"{"a":1,"b":"ok"}"#).unwrap();
        assert_eq!(json_val.0, serde_json::json!({"a": 1, "b": "ok"}));
        let jsonb_val = PgJson::from_sql(&Type::JSONB, b"\x01[1,true,null]").unwrap();
        assert_eq!(jsonb_val.0, serde_json::json!([1, true, null]));
        assert!(PgJson::from_sql(&Type::JSONB, b"\x02{}").is_err());

        // -12345.67: ndigits=3, weight=1, sign=0x4000, dscale=2, digits=[1, 2345, 6700]
        let mut raw = Vec::new();
        for w in [3u16, 1u16, 0x4000u16, 2u16, 1u16, 2345u16, 6700u16] {
            raw.extend_from_slice(&w.to_be_bytes());
        }
        assert_eq!(decode_pg_numeric(&raw).unwrap(), "-12345.67");

        // 0.000005: ndigits=1, weight=-2, sign=0, dscale=6, digits=[500]
        let mut small = Vec::new();
        for w in [1u16, (-2i16) as u16, 0u16, 6u16, 500u16] {
            small.extend_from_slice(&w.to_be_bytes());
        }
        assert_eq!(decode_pg_numeric(&small).unwrap(), "0.000005");

        // NaN: ndigits=0, weight=0, sign=0xC000, dscale=0
        let mut nan = Vec::new();
        for w in [0u16, 0u16, 0xC000u16, 0u16] {
            nan.extend_from_slice(&w.to_be_bytes());
        }
        assert_eq!(decode_pg_numeric(&nan).unwrap(), "NaN");
    }

    #[test]
    #[ignore = "requires DATABASE_URL"]
    fn sql_console_database_runs_show_and_explain_statements() {
        crate::db::TEST_DATABASE_RUNTIME.block_on(show_and_explain_impl());
    }

    /// SHOW / EXPLAIN 原样执行出结果；查询在两种模式下仍各自走 EXPLAIN 前缀与 LIMIT 包裹。
    async fn show_and_explain_impl() {
        let client = get_conn().await.unwrap();
        let run = |sql: &'static str, with_explain: bool| {
            let client = &client;
            async move {
                let stmt = parse(sql).remove(0);
                execute_one(client, &stmt, &stmt.to_string(), with_explain)
                    .await
                    .unwrap()
            }
        };

        for with_explain in [false, true] {
            let show = run("SHOW search_path", with_explain).await;
            assert_eq!(show.error, None);
            assert_eq!(show.columns, ["search_path"]);
            assert_eq!(show.rows.len(), 1);

            let all = run("SHOW ALL;", with_explain).await;
            assert_eq!(all.error, None);
            assert_eq!(all.columns, ["name", "setting", "description"]);
            assert!(all.rows.len() > 1);

            let plan = run("EXPLAIN SELECT 1", with_explain).await;
            assert_eq!(plan.error, None);
            assert_eq!(plan.columns, ["QUERY PLAN"]);
            assert_eq!(plan.explain, None);
        }

        let explained = run("SELECT 1 AS one", true).await;
        assert_eq!(explained.error, None);
        assert!(explained.explain.unwrap().contains("Result"));

        let selected = run("SELECT generate_series(1, 600) AS n", false).await;
        assert_eq!(selected.error, None);
        assert_eq!(selected.columns, ["n"]);
        assert_eq!(selected.rows.len(), MAX_ROWS);
        assert!(selected.truncated);
    }
}
