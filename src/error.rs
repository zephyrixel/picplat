use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
pub type ApiResult<T> = Result<T, (StatusCode, Json<Value>)>;
pub fn api_error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.into() })))
}
