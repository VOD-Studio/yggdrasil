//! SQL 补全用 schema 数据模型。
//!
//! 数据库模式用于后台 SQL 控制台的 CodeMirror 补全。

use serde::{Deserialize, Serialize};

/// SQL 补全用 schema 数据，由 `get_db_schema` server function 填充。
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct SqlSchema {
    pub tables: Vec<SqlTable>,
}

/// 单张表的补全数据：表名 + 列名列表。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SqlTable {
    pub name: String,
    pub columns: Vec<String>,
}
