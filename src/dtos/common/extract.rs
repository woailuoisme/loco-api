//! 自定义 Axum Extractor 扩展模块（`ValidJson<T>` 与 `ValidQuery<T>`）
//!
//! 统一返回强类型 [`AppError`]，按 `API.md` §2.4 / §5.2 渲染扁平 JSON：
//! - 语法错误 / 缺失 Content-Type：`400 BAD_REQUEST`
//! - 字段语义错误 / 校验失败：`422 VALIDATION_FAILED`（含归集的 `errors` 映射）
//! - 脱敏 Axum/serde 原始解析报错，避免泄露内部结构体字段布局。

use axum::extract::{FromRequest, FromRequestParts, Query, Request, rejection::JsonRejection};
use serde::de::DeserializeOwned;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

use crate::errors::AppError;

/// 自动 JSON 解析与校验 Extractor
#[derive(Debug, Clone, Copy, Default)]
pub struct ValidJson<T>(pub T);

impl<T, S> FromRequest<S> for ValidJson<T>
where
    T: DeserializeOwned + Validate + 'static,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let axum::Json(data) = axum::Json::<T>::from_request(req, state).await.map_err(|err| {
            tracing::debug!(error = %err, "JSON request extraction failed");
            match err {
                JsonRejection::JsonDataError(_) => AppError::unprocessable("Invalid request payload"),
                _ => AppError::bad_request("Invalid JSON payload"),
            }
        })?;

        if let Err(validation_errors) = data.validate() {
            return Err(validation_error_from(
                "Invalid request payload parameters",
                &validation_errors,
            ));
        }

        Ok(Self(data))
    }
}

/// 自动 Query 参数解析与校验 Extractor（语义与 `ValidJson` 对齐）
#[derive(Debug, Clone, Copy, Default)]
pub struct ValidQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ValidQuery<T>
where
    T: DeserializeOwned + Validate + 'static,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(data) = Query::<T>::from_request_parts(parts, state).await.map_err(|err| {
            tracing::debug!(error = %err, "Query parameter extraction failed");
            AppError::unprocessable("Invalid query parameters")
        })?;

        if let Err(validation_errors) = data.validate() {
            return Err(validation_error_from(
                "Invalid request query parameters",
                &validation_errors,
            ));
        }

        Ok(Self(data))
    }
}

/// 递归拍平 `validator::ValidationErrors`（覆盖 `Field` / `Struct` / `List` 嵌套错误）
fn collect_validation_errors(
    prefix: &str,
    errors: &ValidationErrors,
    out: &mut serde_json::Map<String, serde_json::Value>,
) {
    for (field, kind) in errors.errors() {
        let key = if prefix.is_empty() {
            field.to_string()
        } else {
            format!("{prefix}.{field}")
        };
        match kind {
            ValidationErrorsKind::Field(field_errors) => {
                let messages: Vec<serde_json::Value> = field_errors
                    .iter()
                    .map(|e| {
                        let text = e
                            .message
                            .as_ref()
                            .map_or_else(|| format!("Invalid value ({})", e.code), ToString::to_string);
                        serde_json::Value::String(text)
                    })
                    .collect();
                if !messages.is_empty() {
                    out.insert(key, serde_json::Value::Array(messages));
                }
            }
            ValidationErrorsKind::Struct(nested) => {
                collect_validation_errors(&key, nested, out);
            }
            ValidationErrorsKind::List(items) => {
                for (idx, nested) in items {
                    collect_validation_errors(&format!("{key}.{idx}"), nested, out);
                }
            }
        }
    }
}

fn validation_error_from(msg: &str, errors: &ValidationErrors) -> AppError {
    let mut map = serde_json::Map::new();
    collect_validation_errors("", errors, &mut map);
    AppError::validation(msg, serde_json::Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        http::Request,
        response::{IntoResponse, Response},
        routing::{get, post},
    };
    use serde::{Deserialize, Serialize};
    use tower::ServiceExt;

    #[derive(Debug, Serialize, Deserialize, Validate)]
    struct DummyPayload {
        #[validate(length(min = 3, message = "Name must be at least 3 chars"))]
        name: String,
    }

    async fn dummy_handler(ValidJson(payload): ValidJson<DummyPayload>) -> Response {
        (axum::http::StatusCode::OK, payload.name).into_response()
    }

    async fn dummy_query_handler(ValidQuery(payload): ValidQuery<DummyPayload>) -> Response {
        (axum::http::StatusCode::OK, payload.name).into_response()
    }

    #[tokio::test]
    async fn test_valid_json_success() {
        let app = Router::new().route("/test", post(dummy_handler));
        let req = Request::builder()
            .method("POST")
            .uri("/test")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"name": "Alice"}"#))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);
    }

    #[tokio::test]
    async fn test_valid_json_validation_failure_422() {
        let app = Router::new().route("/test", post(dummy_handler));
        let req = Request::builder()
            .method("POST")
            .uri("/test")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"name": "ab"}"#))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn test_valid_query_success_and_422() {
        let app = Router::new().route("/query", get(dummy_query_handler));
        let ok_req = Request::builder()
            .method("GET")
            .uri("/query?name=Bob123")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(ok_req).await.unwrap().status(),
            axum::http::StatusCode::OK
        );

        let bad_req = Request::builder()
            .method("GET")
            .uri("/query?name=b")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.oneshot(bad_req).await.unwrap().status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}
