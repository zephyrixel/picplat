use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
    storage::Storage,
};
use axum::{
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use chrono::Utc;
use image::GenericImageView;
use mime_guess::MimeGuess;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tracing::error;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub storage: Storage,
}
#[derive(Debug, Serialize)]
pub struct ImageItem {
    pub key: String,
    pub url: String,
    pub size: i64,
    pub uploaded_at: String,
    pub content_type: String,
}
#[derive(Debug, Deserialize)]
pub struct ImageQuery {
    pub q: Option<String>,
    pub sort: Option<String>,
}
#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub keys: Vec<String>,
}
pub async fn health(State(state): State<AppState>) -> Json<Value> {
    Json(
        json!({ "status": "ok", "storage_configured": state.config.storage_configured(), "bucket": state.config.bucket, "max_upload_bytes": state.config.max_upload_bytes }),
    )
}
pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> ApiResult<Json<ImageItem>> {
    if !authorized(&headers, &state.config) {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "上传未开放匿名访问，请提供 X-Upload-Token",
        ));
    }
    let mut filename = "image".to_owned();
    let mut content_type = String::new();
    let mut bytes = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, format!("读取上传内容失败: {e}")))?
    {
        if field.name() != Some("file") {
            continue;
        }
        filename = field
            .file_name()
            .map(safe_filename)
            .unwrap_or_else(|| "image".into());
        content_type = field.content_type().unwrap_or_default().into();
        bytes = field
            .bytes()
            .await
            .map_err(|e| api_error(StatusCode::BAD_REQUEST, format!("读取文件失败: {e}")))?
            .to_vec();
        break;
    }
    if bytes.is_empty() {
        return Err(api_error(StatusCode::BAD_REQUEST, "未找到文件字段 file"));
    }
    if bytes.len() as u64 > state.config.max_upload_bytes {
        return Err(api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "文件超过大小限制（{}）",
                format_bytes(state.config.max_upload_bytes)
            ),
        ));
    }
    if !state.config.allow_non_image && !content_type.starts_with("image/") {
        return Err(api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "只允许上传图片文件",
        ));
    }
    let dimensions = match image::load_from_memory(&bytes) {
        Ok(image) => Some(image.dimensions()),
        Err(_) if !state.config.allow_non_image => {
            return Err(api_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "文件内容不是有效图片",
            ))
        }
        Err(_) => None,
    };
    let content_type = if content_type.is_empty() {
        MimeGuess::from_path(&filename)
            .first_or_octet_stream()
            .to_string()
    } else {
        content_type
    };
    let key = format!(
        "{}/{}-{}",
        Utc::now().format("%Y/%m/%d"),
        Uuid::new_v4(),
        filename
    );
    let size = bytes.len() as i64;
    state
        .storage
        .put(&key, bytes, &content_type, dimensions)
        .await?;
    Ok(Json(ImageItem {
        key: key.clone(),
        url: state.storage.public_link(&key),
        size,
        uploaded_at: Utc::now().to_rfc3339(),
        content_type,
    }))
}
pub async fn list_images(
    State(state): State<AppState>,
    Query(query): Query<ImageQuery>,
) -> ApiResult<Json<Value>> {
    let client = state.storage.require_client("S3 未配置，图库暂不可用")?;
    let bucket = state.storage.bucket()?;
    let response = client
        .list_objects_v2()
        .bucket(bucket)
        .max_keys(1000)
        .send()
        .await
        .map_err(|e| {
            error!(error = %e, "S3 list failed");
            api_error(StatusCode::BAD_GATEWAY, "无法读取对象存储，请检查 S3 配置")
        })?;
    let mut items = Vec::new();
    for object in response.contents.unwrap_or_default() {
        let Some(key) = object.key else { continue };
        if let Some(q) = &query.q {
            if !key.to_lowercase().contains(&q.to_lowercase()) {
                continue;
            }
        }
        let size = object.size.unwrap_or(0);
        let uploaded_at = object
            .last_modified
            .map(|v| v.to_string())
            .unwrap_or_default();
        items.push(ImageItem {
            url: state.storage.public_link(&key),
            key: key.clone(),
            size,
            uploaded_at,
            content_type: MimeGuess::from_path(&key)
                .first_or_octet_stream()
                .to_string(),
        });
    }
    match query.sort.as_deref() {
        Some("oldest") => items.sort_by(|a, b| a.uploaded_at.cmp(&b.uploaded_at)),
        Some("largest") => items.sort_by(|a, b| b.size.cmp(&a.size)),
        _ => items.sort_by(|a, b| b.uploaded_at.cmp(&a.uploaded_at)),
    };
    Ok(Json(json!({ "items": items })))
}
pub async fn delete_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<DeleteRequest>,
) -> ApiResult<Json<Value>> {
    if !authorized(&headers, &state.config) {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "删除未开放匿名访问，请提供 X-Upload-Token",
        ));
    }
    let client = state
        .storage
        .require_client("S3 未配置，删除功能暂不可用")?;
    let bucket = state.storage.bucket()?;
    if body.keys.is_empty() || body.keys.len() > 1000 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "keys 不能为空且最多 1000 项",
        ));
    }
    for key in &body.keys {
        if !valid_object_key(key) {
            return Err(api_error(StatusCode::BAD_REQUEST, "非法对象键"));
        }
        client
            .delete_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| {
                error!(error = %e, key, "S3 delete failed");
                api_error(StatusCode::BAD_GATEWAY, "对象删除失败")
            })?;
    }
    Ok(Json(json!({ "deleted": body.keys.len() })))
}
pub async fn direct_link(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> ApiResult<Response> {
    if !valid_object_key(&key) {
        return Err(api_error(StatusCode::BAD_REQUEST, "非法对象键"));
    }
    state.storage.require_client("S3 未配置，直链暂不可用")?;
    let mut response = Redirect::temporary(&state.storage.object_url(&key)).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    Ok(response)
}
fn authorized(headers: &HeaderMap, config: &AppConfig) -> bool {
    if config.allow_anonymous_upload {
        return true;
    }
    let Some(expected) = &config.upload_token else {
        return false;
    };
    headers
        .get("x-upload-token")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == expected)
}
fn safe_filename(name: &str) -> String {
    let result: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = result.trim_matches('_');
    if trimmed.is_empty() {
        "image".into()
    } else {
        trimmed.chars().take(100).collect()
    }
}
fn valid_object_key(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('/')
        && !key.contains('\\')
        && !key
            .split('/')
            .any(|segment| segment == "." || segment == "..")
}
fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filenames_are_safe() {
        assert_eq!(
            safe_filename("hello world/../../x.png"),
            "hello_world_.._.._x.png"
        );
        assert_eq!(safe_filename("你好"), "image");
    }
    #[test]
    fn object_key_validation_allows_dots_inside_filenames() {
        assert!(valid_object_key("2026/12/27/id-name..png"));
        assert!(!valid_object_key("../secret"));
        assert!(!valid_object_key("2026/./secret"));
        assert!(!valid_object_key("2026\\secret"));
    }
}
