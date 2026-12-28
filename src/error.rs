use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
pub type ApiError = (StatusCode, Json<Value>);
pub type ApiResult<T> = Result<T, ApiError>;
pub fn api_error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.into() })))
}

pub fn catalog_failure(error: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    tracing::error!(%error, "catalog operation failed");
    api_error(StatusCode::INTERNAL_SERVER_ERROR, "元数据存储暂不可用")
}
pub fn missing() -> (StatusCode, Json<Value>) {
    api_error(StatusCode::NOT_FOUND, "图片不存在")
}
