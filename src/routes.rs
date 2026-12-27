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
use image::{DynamicImage, ImageFormat};
use mime_guess::MimeGuess;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{io::Cursor, sync::Arc};
use tracing::{error, info};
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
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
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "storage_configured": state.config.storage_configured(),
        "storage_mode": if state.config.storage_configured() { "s3" } else { "unconfigured" },
        "bucket": state.config.bucket,
        "max_upload_bytes": state.config.max_upload_bytes,
        "thumbnail_max_dimension": state.config.thumbnail_max_dimension,
    }))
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
    let decoded = match image::load_from_memory(&bytes) {
        Ok(image) => Some(image),
        Err(_) if !state.config.allow_non_image => {
            return Err(api_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "文件内容不是有效图片",
            ))
        }
        Err(_) => None,
    };
    let dimensions = decoded.as_ref().map(GenericImageView::dimensions);
    let content_type = if let Some(media_type) = image_media_type(&bytes) {
        media_type.to_owned()
    } else if content_type.is_empty() {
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
    let thumbnail = decoded
        .as_ref()
        .map(|image| encode_thumbnail(image, state.config.thumbnail_max_dimension))
        .transpose()
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "生成缩略图失败"))?;
    state
        .storage
        .put(&key, bytes, &content_type, dimensions)
        .await?;
    let thumbnail_key = thumbnail.as_ref().map(|_| thumbnail_key(&key));
    if let (Some(thumbnail_key), Some(thumbnail_bytes)) = (&thumbnail_key, thumbnail) {
        if let Err(error) = state
            .storage
            .put(thumbnail_key, thumbnail_bytes, "image/webp", dimensions)
            .await
        {
            let _ = state.storage.delete(&key).await;
            return Err(error);
        }
    }
    info!(key = %key, bytes = size, thumbnail = thumbnail_key.is_some(), "image uploaded");
    Ok(Json(ImageItem {
        key: key.clone(),
        url: state.storage.public_link(&key),
        size,
        uploaded_at: Utc::now().to_rfc3339(),
        content_type,
        thumbnail_url: thumbnail_key
            .as_deref()
            .map(|key| state.storage.public_link(key)),
        width: dimensions.map(|(width, _)| width),
        height: dimensions.map(|(_, height)| height),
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
        if key.starts_with("_thumbs/") {
            continue;
        }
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
            thumbnail_url: Some(state.storage.public_link(&thumbnail_key(&key))),
            width: None,
            height: None,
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
        if let Err((status, _)) = state.storage.delete(&thumbnail_key(key)).await {
            if status != StatusCode::SERVICE_UNAVAILABLE {
                error!(key, "thumbnail delete failed after original deletion");
            }
        }
    }
    info!(count = body.keys.len(), "images deleted");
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
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    Ok(response)
}
fn thumbnail_key(key: &str) -> String {
    format!("_thumbs/{key}.webp")
}

fn image_media_type(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

fn encode_thumbnail(image: &DynamicImage, max_dimension: u32) -> image::ImageResult<Vec<u8>> {
    let thumbnail = image.thumbnail(max_dimension, max_dimension);
    let mut output = Cursor::new(Vec::new());
    thumbnail.write_to(&mut output, ImageFormat::WebP)?;
    Ok(output.into_inner())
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
    #[test]
    fn thumbnails_are_bounded_and_webp_encoded() {
        let source = DynamicImage::new_rgb8(16, 8);
        let bytes = encode_thumbnail(&source, 4).expect("thumbnail should encode");
        let decoded = image::load_from_memory(&bytes).expect("thumbnail should decode");
        assert_eq!(decoded.dimensions(), (4, 2));
        assert_eq!(image_media_type(&bytes), Some("image/webp"));
        assert_eq!(
            thumbnail_key("2026/12/27/a.png"),
            "_thumbs/2026/12/27/a.png.webp"
        );
    }
}
