use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
    metrics::AppMetrics,
    storage::Storage,
};
use axum::{
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use image::GenericImageView;
use image::{DynamicImage, ImageFormat};
use mime_guess::MimeGuess;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Cursor, sync::Arc, time::Duration};
use tokio::time::timeout;
use tracing::{error, info};
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub storage: Storage,
    pub metrics: Arc<AppMetrics>,
}
#[derive(Clone, Debug, Serialize)]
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
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}
#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub keys: Vec<String>,
}
pub async fn health(State(state): State<AppState>) -> Response {
    let readiness = if state.config.storage_configured() {
        match timeout(Duration::from_secs(3), state.storage.readiness()).await {
            Ok(Ok(())) => json!({ "ready": true }),
            Ok(Err(error)) => json!({ "ready": false, "error": error }),
            Err(_) => json!({ "ready": false, "error": "S3 readiness check timed out" }),
        }
    } else {
        json!({ "ready": false, "error": "S3 未配置" })
    };
    let storage_ready = readiness
        .get("ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let status = if !state.config.storage_configured() || storage_ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(json!({
        "status": if storage_ready || !state.config.storage_configured() { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "storage_configured": state.config.storage_configured(),
        "storage_mode": if state.config.storage_configured() { "s3" } else { "unconfigured" },
        "bucket": state.config.bucket,
        "storage_ready": readiness,
        "max_upload_bytes": state.config.max_upload_bytes,
        "thumbnail_max_dimension": state.config.thumbnail_max_dimension,
    })),
    )
        .into_response()
}
pub async fn metrics(State(state): State<AppState>) -> Response {
    match state.metrics.render() {
        Ok(body) => (
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("metrics encoding failed: {error}") })),
        )
            .into_response(),
    }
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
    let digest = sha256_digest(&bytes);
    if let Some(existing) = state.storage.find_by_sha256(&digest).await? {
        info!(
            key = %existing.key,
            sha256 = %digest,
            "image upload deduplicated"
        );
        return Ok(Json(ImageItem {
            key: existing.key.clone(),
            url: state.storage.public_link(&existing.key),
            size: existing.size,
            uploaded_at: existing.uploaded_at,
            content_type: existing.content_type,
            thumbnail_url: Some(state.storage.public_link(&thumbnail_key(&existing.key))),
            width: existing.width,
            height: existing.height,
        }));
    }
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
    let uploaded_at = Utc::now().to_rfc3339();
    let mut metadata = std::collections::HashMap::new();
    metadata.insert("sha256".to_owned(), digest.clone());
    metadata.insert("size".to_owned(), size.to_string());
    metadata.insert("uploaded-at".to_owned(), uploaded_at.clone());
    state
        .storage
        .put_with_metadata(&key, bytes, &content_type, dimensions, metadata)
        .await?;
    let thumb_key = thumbnail.as_ref().map(|_| thumbnail_key(&key));
    if let (Some(thumbnail_key), Some(thumbnail_bytes)) = (&thumb_key, thumbnail) {
        if let Err(error) = state
            .storage
            .put(thumbnail_key, thumbnail_bytes, "image/webp", dimensions)
            .await
        {
            let _ = state.storage.delete(&key).await;
            return Err(error);
        }
    }
    if let Err(error) = state
        .storage
        .put_sha256_index(&digest, &key, size, &content_type, &uploaded_at, dimensions)
        .await
    {
        let _ = state.storage.delete(&key).await;
        if thumb_key.is_some() {
            let _ = state.storage.delete(&thumbnail_key(&key)).await;
        }
        return Err(error);
    }
    info!(key = %key, bytes = size, thumbnail = thumb_key.is_some(), "image uploaded");
    Ok(Json(ImageItem {
        key: key.clone(),
        url: state.storage.public_link(&key),
        size,
        uploaded_at,
        content_type,
        thumbnail_url: thumb_key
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
    let sort = normalize_sort(query.sort.as_deref());
    let search = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(40).clamp(1, 100);
    let boundary = decode_cursor(query.cursor.as_deref(), &search, sort, limit)?;
    let objects = list_all_objects(client, bucket).await?;
    let mut items = Vec::new();
    for object in objects {
        let Some(key) = object.key else { continue };
        if key.starts_with("_thumbs/") || key.starts_with("_index/") {
            continue;
        }
        if !search.is_empty() && !key.to_lowercase().contains(&search.to_lowercase()) {
            continue;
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
    sort_items(&mut items, sort);
    let start = boundary
        .as_ref()
        .and_then(|boundary| {
            items
                .iter()
                .position(|item| is_after_boundary(item, boundary, sort))
        })
        .unwrap_or_else(|| if boundary.is_some() { items.len() } else { 0 });
    let end = (start + limit).min(items.len());
    let page = items[start..end].to_vec();
    let next_cursor = if end < items.len() {
        Some(encode_cursor(&items[end - 1], &search, sort, limit))
    } else {
        None
    };
    Ok(Json(json!({
        "items": page,
        "next_cursor": next_cursor,
        "has_more": end < items.len(),
    })))
}

async fn list_all_objects(
    client: &aws_sdk_s3::Client,
    bucket: &str,
) -> ApiResult<Vec<aws_sdk_s3::types::Object>> {
    let mut objects = Vec::new();
    let mut continuation = None;
    loop {
        let mut request = client.list_objects_v2().bucket(bucket).max_keys(1000);
        if let Some(token) = continuation.as_deref() {
            request = request.continuation_token(token);
        }
        let response = request.send().await.map_err(|e| {
            error!(error = %e, "S3 list failed");
            api_error(StatusCode::BAD_GATEWAY, "无法读取对象存储，请检查 S3 配置")
        })?;
        objects.extend(response.contents.unwrap_or_default());
        continuation = response.next_continuation_token;
        if continuation.is_none() {
            break;
        }
    }
    Ok(objects)
}

#[derive(Debug, Deserialize, Serialize)]
struct GalleryCursor {
    query: String,
    sort: String,
    limit: usize,
    boundary: CursorBoundary,
}

#[derive(Debug, Deserialize, Serialize)]
struct CursorBoundary {
    key: String,
    uploaded_at: String,
    size: i64,
}

fn normalize_sort(value: Option<&str>) -> &str {
    match value {
        Some("oldest") => "oldest",
        Some("largest") => "largest",
        _ => "newest",
    }
}

fn encode_cursor(item: &ImageItem, query: &str, sort: &str, limit: usize) -> String {
    let cursor = GalleryCursor {
        query: query.to_owned(),
        sort: sort.to_owned(),
        limit,
        boundary: CursorBoundary {
            key: item.key.clone(),
            uploaded_at: item.uploaded_at.clone(),
            size: item.size,
        },
    };
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).expect("gallery cursor is serializable"))
}

fn decode_cursor(
    cursor: Option<&str>,
    query: &str,
    sort: &str,
    limit: usize,
) -> ApiResult<Option<CursorBoundary>> {
    let Some(cursor) = cursor else {
        return Ok(None);
    };
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "图库游标无效，请重新加载图库"))?;
    let value: GalleryCursor = serde_json::from_slice(&bytes)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "图库游标无效，请重新加载图库"))?;
    if value.query != query || value.sort != sort || value.limit != limit {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "图库游标与当前筛选条件不匹配，请重新加载图库",
        ));
    }
    Ok(Some(value.boundary))
}

fn is_after_boundary(item: &ImageItem, boundary: &CursorBoundary, sort: &str) -> bool {
    match sort {
        "oldest" => {
            item.uploaded_at > boundary.uploaded_at
                || (item.uploaded_at == boundary.uploaded_at && item.key > boundary.key)
        }
        "largest" => {
            item.size < boundary.size || (item.size == boundary.size && item.key > boundary.key)
        }
        _ => {
            item.uploaded_at < boundary.uploaded_at
                || (item.uploaded_at == boundary.uploaded_at && item.key < boundary.key)
        }
    }
}

fn sort_items(items: &mut [ImageItem], sort: &str) {
    match sort {
        "oldest" => items.sort_by(|a, b| {
            a.uploaded_at
                .cmp(&b.uploaded_at)
                .then_with(|| a.key.cmp(&b.key))
        }),
        "largest" => items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key))),
        _ => items.sort_by(|a, b| {
            b.uploaded_at
                .cmp(&a.uploaded_at)
                .then_with(|| b.key.cmp(&a.key))
        }),
    }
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
        let digest = state.storage.sha256_for_object(key).await;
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
        if let Some(digest) = digest {
            if let Err(error) = state.storage.delete_sha256_index(&digest).await {
                error!(key, digest = %digest, ?error, "SHA-256 index delete failed after original deletion");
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

fn sha256_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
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
    #[test]
    fn gallery_cursor_is_opaque_and_bound_to_filters() {
        let item = ImageItem {
            key: "last.png".into(),
            url: String::new(),
            size: 40,
            uploaded_at: "2026-12-27T00:00:00Z".into(),
            content_type: "image/png".into(),
            thumbnail_url: None,
            width: None,
            height: None,
        };
        let cursor = encode_cursor(&item, "holiday", "largest", 40);
        let boundary = decode_cursor(Some(&cursor), "holiday", "largest", 40)
            .unwrap()
            .expect("cursor boundary");
        assert_eq!(boundary.key, "last.png");
        assert!(decode_cursor(Some(&cursor), "other", "largest", 40).is_err());
        assert!(decode_cursor(Some(&cursor), "holiday", "largest", 20).is_err());
        assert!(decode_cursor(Some("broken"), "holiday", "largest", 40).is_err());
    }
    #[test]
    fn sha256_digest_is_stable() {
        assert_eq!(
            sha256_digest(b"picplat"),
            "bf3c05ea140d755c48acde26dcfd27467686429a486d62d3b95f76d2e1a79fac"
        );
    }
    #[test]
    fn gallery_sorting_has_deterministic_tie_breakers() {
        let mut items = vec![
            ImageItem {
                key: "b.png".into(),
                url: String::new(),
                size: 10,
                uploaded_at: "2026-12-27T00:00:00Z".into(),
                content_type: "image/png".into(),
                thumbnail_url: None,
                width: None,
                height: None,
            },
            ImageItem {
                key: "a.png".into(),
                url: String::new(),
                size: 10,
                uploaded_at: "2026-12-27T00:00:00Z".into(),
                content_type: "image/png".into(),
                thumbnail_url: None,
                width: None,
                height: None,
            },
        ];
        sort_items(&mut items, "largest");
        assert_eq!(
            items
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        sort_items(&mut items, "newest");
        assert_eq!(
            items
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
    }
}
