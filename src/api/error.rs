//! 应用内部错误与 JSON 接口的公开错误契约。
//!
//! [`AppError`](crate::api::error::AppError) 保留服务端上下文，只有脱敏后的
//! [`ApiError`](crate::api::error::ApiError) 可以通过 HTTP 发送给调用方。
//! 业务类别由枚举标签传输，消息只用于展示，不能参与错误分类。

use serde::{Deserialize, Serialize};

/// JSON 接口和模板使用的公开错误。
///
/// `Framework` 保留网络、编解码等基础设施错误；其原始文本不应直接显示给用户。
///
/// 线格式是相邻标签 `{"code": "...", "message": ...}`；反序列化通过 `RawApiError`
/// 兼容 `Unavailable` 的无消息或 `null` 表示，并校验各类消息的形态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "code",
    content = "message",
    rename_all = "snake_case",
    try_from = "RawApiError"
)]
pub enum ApiError {
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    BadRequest(String),
    Unavailable,
    Internal(String),
    Framework(FrameworkError),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(message)
            | Self::Forbidden(message)
            | Self::NotFound(message)
            | Self::BadRequest(message)
            | Self::Internal(message) => f.write_str(message),
            Self::Unavailable | Self::Framework(_) => f.write_str("服务暂时不可用"),
        }
    }
}

impl std::error::Error for ApiError {}

/// 公开错误中沿用的传输与编解码分类。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameworkError {
    Registration(String),
    Request(String),
    Response(String),
    ServerError(String),
    MiddlewareError(String),
    Deserialization(String),
    Serialization(String),
    Args(String),
    MissingArg(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawMessage {
    Text(String),
    Framework(FrameworkError),
}

#[derive(Deserialize)]
struct RawApiError {
    code: String,
    #[serde(default)]
    message: Option<RawMessage>,
}

impl TryFrom<RawApiError> for ApiError {
    type Error = String;

    fn try_from(raw: RawApiError) -> Result<Self, Self::Error> {
        let text = |message: Option<RawMessage>| match message {
            Some(RawMessage::Text(text)) => Ok(text),
            None => Err("missing field `message`".to_string()),
            Some(_) => Err("message 应为字符串".to_string()),
        };
        match raw.code.as_str() {
            "unauthorized" => Ok(Self::Unauthorized(text(raw.message)?)),
            "forbidden" => Ok(Self::Forbidden(text(raw.message)?)),
            "not_found" => Ok(Self::NotFound(text(raw.message)?)),
            "bad_request" => Ok(Self::BadRequest(text(raw.message)?)),
            "internal" => Ok(Self::Internal(text(raw.message)?)),
            "unavailable" => match raw.message {
                None => Ok(Self::Unavailable),
                Some(_) => Err("unavailable 不带 message".to_string()),
            },
            "framework" => match raw.message {
                Some(RawMessage::Framework(err)) => Ok(Self::Framework(err)),
                None => Err("missing field `message`".to_string()),
                Some(_) => Err("framework 的 message 应为 {变体: 文本}".to_string()),
            },
            other => Err(format!("unknown variant `{other}`")),
        }
    }
}

/// 应用层内部错误；数据库细节只写日志，不进入公开契约。
#[derive(Debug)]
pub enum AppError {
    /// 未认证（401）。
    Unauthorized(&'static str),
    /// 无权限（403）。
    Forbidden(&'static str),
    /// 资源不存在（404）。
    NotFound(&'static str),
    /// 业务规则拒绝，消息原样透传给用户。
    BadRequest(String),
    DbConn(String),
    Query(String),
    Transaction(String),
    /// 已脱敏、可展示的内部错误提示。
    Internal(&'static str),
}

impl AppError {
    /// 记录完整 source 链，对外仅保留错误类别。
    pub fn db_conn(e: impl std::error::Error) -> Self {
        tracing::error!(
            "DB connection failed: {}",
            crate::db::format_with_sources(&e)
        );
        AppError::DbConn("connection error".to_string())
    }

    /// 记录 SQL 错误，查询细节不得传给客户端。
    pub fn query(e: impl std::error::Error) -> Self {
        tracing::error!("Query failed: {}", crate::db::format_with_sources(&e));
        AppError::Query("query error".to_string())
    }

    /// 记录事务错误，事务细节不得传给客户端。
    pub fn tx(e: impl std::error::Error) -> Self {
        tracing::error!("Transaction failed: {}", crate::db::format_with_sources(&e));
        AppError::Transaction("transaction error".to_string())
    }
}

impl From<AppError> for ApiError {
    fn from(err: AppError) -> Self {
        match err {
            AppError::Unauthorized(message) => Self::Unauthorized(message.into()),
            AppError::Forbidden(message) => Self::Forbidden(message.into()),
            AppError::NotFound(message) => Self::NotFound(message.into()),
            AppError::BadRequest(message) => Self::BadRequest(message),
            AppError::DbConn(_) => Self::Unavailable,
            AppError::Query(_) | AppError::Transaction(_) => Self::Internal("操作失败".into()),
            AppError::Internal(message) => Self::Internal(message.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(response: &str) -> ApiError {
        serde_json::from_str(response).unwrap_or_else(|error| {
            ApiError::Framework(FrameworkError::Deserialization(error.to_string()))
        })
    }

    fn roundtrip(error: &ApiError) -> ApiError {
        decode(&serde_json::to_string(error).unwrap())
    }

    #[test]
    fn business_categories_survive_server_function_encoding() {
        // 消息刻意相同：分类不能依赖展示文本。
        for error in [
            ApiError::from(AppError::Unauthorized("not_found:相同消息")),
            ApiError::from(AppError::Forbidden("not_found:相同消息")),
            ApiError::from(AppError::NotFound("not_found:相同消息")),
            ApiError::from(AppError::BadRequest("not_found:相同消息".into())),
            ApiError::from(AppError::Internal("not_found:相同消息")),
            ApiError::Unavailable,
        ] {
            assert_eq!(roundtrip(&error), error);
        }
    }

    #[test]
    fn database_details_never_cross_the_wire() {
        for (internal, expected) in [
            (
                AppError::DbConn("postgres://admin:secret@localhost:5432/private".into()),
                ApiError::Unavailable,
            ),
            (
                AppError::Query("SELECT password FROM users".into()),
                ApiError::Internal("操作失败".into()),
            ),
            (
                AppError::Transaction("deadlock detected on UPDATE posts".into()),
                ApiError::Internal("操作失败".into()),
            ),
        ] {
            let error = ApiError::from(internal);
            assert_eq!(error, expected);
            assert_eq!(roundtrip(&error), expected);
        }
    }

    #[test]
    fn malformed_responses_remain_framework_errors() {
        assert!(matches!(
            decode("not_found:代理错误页"),
            ApiError::Framework(FrameworkError::Deserialization(_))
        ));
        let error = ApiError::Framework(FrameworkError::Request("not_found".into()));
        assert!(matches!(
            roundtrip(&error),
            ApiError::Framework(FrameworkError::Request(_))
        ));
    }

    #[test]
    fn wire_format_decodes_independent_of_field_order() {
        let not_found = ApiError::NotFound("文章不存在".into());
        assert_eq!(
            decode(r#"{"code":"not_found","message":"文章不存在"}"#),
            not_found
        );
        assert_eq!(
            decode(r#"{"message":"文章不存在","code":"not_found"}"#),
            not_found
        );
        assert_eq!(decode(r#"{"code":"unavailable"}"#), ApiError::Unavailable);
        assert_eq!(
            decode(r#"{"code":"unavailable","message":null}"#),
            ApiError::Unavailable
        );
        assert_eq!(
            decode(r#"{"code":"framework","message":{"Request":"x"}}"#),
            ApiError::Framework(FrameworkError::Request("x".into()))
        );
        assert!(matches!(
            decode(r#"{"code":"teapot","message":"x"}"#),
            ApiError::Framework(FrameworkError::Deserialization(_))
        ));
    }

    #[test]
    fn framework_variants_round_trip() {
        let variants: [fn(String) -> FrameworkError; 9] = [
            FrameworkError::Registration,
            FrameworkError::Request,
            FrameworkError::Response,
            FrameworkError::ServerError,
            FrameworkError::MiddlewareError,
            FrameworkError::Deserialization,
            FrameworkError::Serialization,
            FrameworkError::Args,
            FrameworkError::MissingArg,
        ];
        for variant in variants {
            let error = ApiError::Framework(variant("m".into()));
            assert_eq!(roundtrip(&error), error);
        }
    }
}
