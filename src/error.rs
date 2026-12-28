use axum::{http::StatusCode, Json};
use serde_json::{json, Value};

pub type ApiError = (StatusCode, Json<Value>);
pub type ApiResult<T> = Result<T, ApiError>;

pub fn api_error(status: StatusCode, message: impl Into<String>) -> ApiError {
    (status, Json(json!({ "error": message.into() })))
}

pub fn bad_request(message: impl Into<String>) -> ApiError {
    api_error(StatusCode::BAD_REQUEST, message)
}

pub fn catalog_failure(error: impl std::fmt::Display) -> ApiError {
    tracing::error!(%error, "catalog operation failed");
    api_error(StatusCode::INTERNAL_SERVER_ERROR, "元数据存储暂不可用")
}

pub fn missing() -> ApiError {
    api_error(StatusCode::NOT_FOUND, "媒体不存在")
}
