use crate::{
    auth::{AuthStore, Identity, TokenInfo},
    catalog::{
        Album, CatalogMedia, CatalogStore, DiscoveredMedia, LibraryCatalog, MultipartSession, Tag,
    },
    config::AppConfig,
    error::{api_error, ApiResult},
    metrics::AppMetrics,
    moderation,
    purge::{Change, PurgeQueue},
    stats::AccessStats,
    storage::{thumbnail_key, variant_prefix, MultipartPart, Storage},
    transcode::{self, TranscodeQueue},
};
use axum::{
    body::Bytes,
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageEncoder, ImageFormat};
use mime_guess::MimeGuess;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Cursor, sync::Arc, time::Duration};
use tokio::time::timeout;
use tracing::{error, info};
use uuid::Uuid;

mod delivery;
pub use delivery::{access_stats, direct_link, image_variant, sign_link};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub storage: Storage,
    pub metrics: Arc<AppMetrics>,
    pub auth: Option<Arc<AuthStore>>,
    pub stats: Option<Arc<AccessStats>>,
    pub catalog: Arc<CatalogStore>,
    pub purge: Option<PurgeQueue>,
    pub transcode: Option<Arc<TranscodeQueue>>,
}
#[derive(Clone, Debug, Default, Serialize)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moderation_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcode_status: Option<transcode::TranscodeStatus>,
}
#[derive(Debug, Deserialize)]
pub struct ImageQuery {
    pub q: Option<String>,
    pub sort: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    pub album: Option<i64>,
    pub tag: Option<String>,
    pub folder: Option<String>,
}
#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct CollectionRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct OrganizeRequest {
    pub keys: Vec<String>,
    pub album_id: Option<i64>,
    #[serde(default)]
    pub clear_album: bool,
    pub folder: Option<String>,
    pub tags: Option<Vec<String>>,
    pub filename: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}
#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct MultipartInitiateRequest {
    pub filename: String,
    pub content_type: Option<String>,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MultipartCompleteRequest {
    #[serde(default)]
    pub parts: Vec<MultipartPartRequest>,
}

#[derive(Debug, Deserialize)]
pub struct MultipartPartRequest {
    pub part_number: i32,
    pub etag: String,
}

fn select_multipart_parts(
    mut parts: Vec<MultipartPart>,
    requested: &[MultipartPartRequest],
    expected_size: i64,
) -> ApiResult<Vec<MultipartPart>> {
    if !requested.is_empty() {
        let requested: std::collections::HashMap<i32, &str> = requested
            .iter()
            .map(|part| (part.part_number, part.etag.as_str()))
            .collect();
        parts.retain(|part| {
            requested
                .get(&part.part_number)
                .is_some_and(|etag| *etag == part.etag)
        });
    }
    parts.sort_by_key(|part| part.part_number);
    if parts.is_empty()
        || parts.first().is_some_and(|part| part.part_number != 1)
        || parts
            .windows(2)
            .any(|pair| pair[0].part_number + 1 != pair[1].part_number)
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "分片未上传完整，无法合并",
        ));
    }
    let total: i64 = parts.iter().map(|part| part.size).sum();
    if total != expected_size {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "分片未上传完整，无法合并",
        ));
    }
    Ok(parts)
}

pub async fn auth_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> ApiResult<Response> {
    let Some(auth) = state.auth.as_ref() else {
        return Ok(Json(json!({"authenticated": false, "auth_enabled": false})).into_response());
    };
    let key = format!("{}:{}", rate_key(&headers), body.username.trim());
    if !auth.allow_rate("login", &key) {
        return Err(api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "登录尝试过于频繁，请稍后再试",
        ));
    }
    let (user, session, csrf) = auth.login(body.username.trim(), &body.password)?;
    let mut response = Json(json!({"authenticated": true, "auth_enabled": true, "username": user.username, "quota_bytes": user.quota_bytes, "quota_files": user.quota_files, "used_bytes": user.used_bytes, "used_files": user.used_files})).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth.session_cookie(&session)).unwrap(),
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth.csrf_cookie(&csrf)).unwrap(),
    );
    Ok(response)
}

pub async fn auth_logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    let Some(auth) = state.auth.as_ref() else {
        return Ok(Json(json!({"authenticated": false, "auth_enabled": false})).into_response());
    };
    if let Some(identity) = auth.identity_from_headers(&headers)? {
        if !auth.csrf_valid(&identity, &headers) {
            return Err(api_error(StatusCode::FORBIDDEN, "缺少或无效的 CSRF Token"));
        }
        auth.audit(Some(identity.user.id), "logout", json!({}));
    }
    auth.logout(&headers);
    let mut response = Json(json!({"authenticated": false, "auth_enabled": true})).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth.clear_session_cookie()).unwrap(),
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth.clear_csrf_cookie()).unwrap(),
    );
    Ok(response)
}

pub async fn auth_me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let Some(auth) = state.auth.as_ref() else {
        return Ok(Json(json!({"authenticated": false, "auth_enabled": false})));
    };
    let Some(identity) = auth.identity_from_headers(&headers)? else {
        return Ok(Json(json!({"authenticated": false, "auth_enabled": true})));
    };
    check_api_rate(&state, &headers, Some(&identity))?;
    Ok(Json(
        json!({"authenticated": true, "auth_enabled": true, "username": identity.user.username, "quota_bytes": identity.user.quota_bytes, "quota_files": identity.user.quota_files, "used_bytes": identity.user.used_bytes, "used_files": identity.user.used_files}),
    ))
}

pub async fn list_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<TokenInfo>>> {
    let identity = require_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let Some(auth) = state.auth.as_ref() else {
        return Ok(Json(Vec::new()));
    };
    Ok(Json(auth.list_tokens(
        identity.map(|value| value.user.id).unwrap_or_default(),
    )?))
}

pub async fn create_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TokenRequest>,
) -> ApiResult<Response> {
    let identity = require_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let Some(auth) = state.auth.as_ref() else {
        return Err(api_error(StatusCode::NOT_IMPLEMENTED, "鉴权未启用"));
    };
    let identity = identity.ok_or_else(|| api_error(StatusCode::UNAUTHORIZED, "请先登录"))?;
    let (info, token) = auth.create_token(identity.user.id, &body.name)?;
    Ok(Json(json!({"token": token, "id": info.id, "name": info.name, "created_at": info.created_at, "warning": "Token 只显示这一次，请立即保存"})).into_response())
}

pub async fn revoke_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let identity = require_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let Some(auth) = state.auth.as_ref() else {
        return Err(api_error(StatusCode::NOT_IMPLEMENTED, "鉴权未启用"));
    };
    auth.revoke_token(
        identity
            .ok_or_else(|| api_error(StatusCode::UNAUTHORIZED, "请先登录"))?
            .user
            .id,
        id,
    )?;
    Ok(Json(json!({"revoked": true})))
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
        "multipart_threshold_bytes": state.config.multipart_threshold_bytes,
        "multipart_chunk_bytes": state.config.multipart_chunk_bytes,
        "moderation_configured": moderation::configured(&state.config),
        "watermark_scope": state.config.watermark_scope,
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
    let identity = if state.auth.is_some() {
        require_write_identity(&state, &headers)?
    } else {
        if !authorized(&headers, &state.config) {
            return Err(api_error(
                StatusCode::UNAUTHORIZED,
                "上传未开放匿名访问，请提供 X-Upload-Token",
            ));
        }
        None
    };
    if let Some(auth) = state.auth.as_ref() {
        if !auth.allow_rate(
            "upload",
            &identity
                .as_ref()
                .map(|value| value.user.id.to_string())
                .unwrap_or_else(|| rate_key(&headers)),
        ) {
            return Err(api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "上传请求过于频繁，请稍后再试",
            ));
        }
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
    if state.auth.is_none() {
        if let Some(existing) = state.storage.find_by_sha256(&digest).await? {
            info!(
                key = %existing.key,
                sha256 = %digest,
                "image upload deduplicated"
            );
            let item = ImageItem {
                key: existing.key,
                size: existing.size,
                uploaded_at: existing.uploaded_at,
                content_type: existing.content_type,
                width: existing.width,
                height: existing.height,
                ..Default::default()
            };
            state
                .catalog
                .upsert_uploaded(&DiscoveredMedia {
                    key: item.key.clone(),
                    owner_id: None,
                    filename: item.key.rsplit('/').next().unwrap_or("image").to_owned(),
                    uploaded_at: item.uploaded_at.clone(),
                    size: item.size,
                    content_type: item.content_type.clone(),
                    width: item.width,
                    height: item.height,
                })
                .map_err(catalog_failure)?;
            return Ok(Json(item.with_links(&state.storage, true)));
        }
    }
    let reserved_user = identity.as_ref().map(|value| value.user.id);
    if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
        auth.reserve_quota(user_id, bytes.len() as u64)?;
    }
    let key = format!(
        "{}{}/{}-{}",
        identity
            .as_ref()
            .map(|value| format!("users/{}/", value.user.id))
            .unwrap_or_default(),
        Utc::now().format("%Y/%m/%d"),
        Uuid::new_v4(),
        filename
    );
    let size = bytes.len() as i64;
    let thumbnail = if state.transcode.is_some() {
        None
    } else {
        decoded
            .as_ref()
            .map(|image| encode_thumbnail(image, state.config.thumbnail_max_dimension))
            .transpose()
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "生成缩略图失败"))?
    };
    let uploaded_at = Utc::now().to_rfc3339();
    let mut metadata = std::collections::HashMap::new();
    metadata.insert("sha256".to_owned(), digest.clone());
    metadata.insert("size".to_owned(), size.to_string());
    metadata.insert("uploaded-at".to_owned(), uploaded_at.clone());
    if let Some(user_id) = reserved_user {
        metadata.insert("owner-id".to_owned(), user_id.to_string());
    }
    if let Err(error) = state
        .storage
        .put_with_metadata(&key, bytes, &content_type, dimensions, metadata)
        .await
    {
        if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
            auth.release_quota(user_id, size as u64);
        }
        return Err(error);
    }
    let mut moderation_status = "approved";
    if state.config.moderation_sync && moderation::configured(&state.config) {
        let status = moderation::notify(
            state.config.clone(),
            moderation::ModerationPayload {
                event: "upload",
                key: &key,
                sha256: &digest,
                size,
                content_type: &content_type,
                width: dimensions.map(|v| v.0),
                height: dimensions.map(|v| v.1),
            },
        )
        .await
        .map_err(|error| {
            api_error(
                StatusCode::BAD_GATEWAY,
                format!("内容审核钩子失败: {error}"),
            )
        })?;
        if status == moderation::ModerationStatus::Rejected {
            let _ = state.storage.delete(&key).await;
            if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
                auth.release_quota(user_id, size as u64);
            }
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "图片未通过内容审核",
            ));
        }
        moderation_status = status.as_str();
    }
    let thumb_key = thumbnail.as_ref().map(|_| thumbnail_key(&key));
    if let (Some(thumbnail_key), Some(thumbnail_bytes)) = (&thumb_key, thumbnail) {
        if let Err(error) = state
            .storage
            .put(thumbnail_key, thumbnail_bytes, "image/webp", dimensions)
            .await
        {
            let _ = state.storage.delete(&key).await;
            if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
                auth.release_quota(user_id, size as u64);
            }
            return Err(error);
        }
    }
    if state.auth.is_none() {
        if let Err(error) = state
            .storage
            .put_sha256_index(&digest, &key, size, &content_type, &uploaded_at, dimensions)
            .await
        {
            let _ = state.storage.delete(&key).await;
            if thumb_key.is_some() {
                let _ = state.storage.delete(&thumbnail_key(&key)).await;
            }
            if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
                auth.release_quota(user_id, size as u64);
            }
            return Err(error);
        }
    }
    if let Err(error) = state.catalog.upsert_uploaded(&DiscoveredMedia {
        key: key.clone(),
        owner_id: reserved_user.map(|value| value),
        filename: key.rsplit('/').next().unwrap_or("image").to_owned(),
        uploaded_at: uploaded_at.clone(),
        size,
        content_type: content_type.clone(),
        width: dimensions.map(|(width, _)| width),
        height: dimensions.map(|(_, height)| height),
    }) {
        let _ = state.storage.delete(&key).await;
        if thumb_key.is_some() {
            let _ = state.storage.delete(&thumbnail_key(&key)).await;
        }
        if state.auth.is_none() {
            let _ = state.storage.delete_sha256_index(&digest).await;
        }
        if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
            auth.release_quota(user_id, size as u64);
        }
        return Err(catalog_failure(error));
    }
    if let (Some(auth), Some(user_id)) = (state.auth.as_ref(), reserved_user) {
        auth.audit(Some(user_id), "upload", json!({"key": key, "bytes": size}));
    }
    if let Some(queue) = &state.transcode {
        if decoded.is_some() {
            if let Err(error) = queue.enqueue_thumbnail(&key) {
                error!(%error, key, "transcode job enqueue failed");
            }
        }
    }
    if moderation::configured(&state.config) {
        let _ = state.catalog.set_moderation_status(
            &key,
            if state.config.moderation_sync {
                moderation_status
            } else {
                "pending"
            },
        );
        if !state.config.moderation_sync {
            let config = state.config.clone();
            let catalog = state.catalog.clone();
            let key_for_hook = key.clone();
            let digest_for_hook = digest.clone();
            let type_for_hook = content_type.clone();
            tokio::spawn(async move {
                let payload = moderation::ModerationPayload {
                    event: "upload",
                    key: &key_for_hook,
                    sha256: &digest_for_hook,
                    size,
                    content_type: &type_for_hook,
                    width: dimensions.map(|v| v.0),
                    height: dimensions.map(|v| v.1),
                };
                match moderation::notify(config, payload).await {
                    Ok(status) => {
                        let _ = catalog.set_moderation_status(&key_for_hook, status.as_str());
                    }
                    Err(error) => {
                        error!(%error, key = %key_for_hook, "内容审核钩子失败，图片保持待审")
                    }
                }
            });
        }
    }
    info!(key = %key, bytes = size, thumbnail = thumb_key.is_some(), "image uploaded");
    if let Some(purge) = &state.purge {
        purge.invalidate(&state.storage, &key, Change::Upsert);
    }
    Ok(Json(
        ImageItem {
            key,
            size,
            uploaded_at,
            content_type,
            width: dimensions.map(|(width, _)| width),
            height: dimensions.map(|(_, height)| height),
            ..Default::default()
        }
        .with_links(&state.storage, thumb_key.is_some() || decoded.is_some()),
    ))
}

fn upload_identity(state: &AppState, headers: &HeaderMap) -> ApiResult<Option<Identity>> {
    if state.auth.is_some() {
        require_write_identity(state, headers)
    } else if authorized(headers, &state.config) {
        Ok(None)
    } else {
        Err(api_error(
            StatusCode::UNAUTHORIZED,
            "上传未开放匿名访问，请提供 X-Upload-Token",
        ))
    }
}

fn multipart_owner_matches(session: &MultipartSession, identity: Option<&Identity>) -> bool {
    match (session.owner_id, identity) {
        (None, None) => true,
        (Some(owner), Some(identity)) => owner == identity.user.id,
        _ => false,
    }
}

pub async fn multipart_initiate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<MultipartInitiateRequest>,
) -> ApiResult<Json<Value>> {
    let identity = upload_identity(&state, &headers)?;
    if let Some(auth) = state.auth.as_ref() {
        let key = identity
            .as_ref()
            .map(|value| value.user.id.to_string())
            .unwrap_or_else(|| rate_key(&headers));
        if !auth.allow_rate("upload", &key) {
            return Err(api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "上传请求过于频繁，请稍后再试",
            ));
        }
    }
    if body.size == 0 || body.size > state.config.max_upload_bytes {
        return Err(api_error(StatusCode::PAYLOAD_TOO_LARGE, "文件大小超过限制"));
    }
    if body.size < state.config.multipart_threshold_bytes {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "文件未达到分片上传阈值，请使用普通上传接口",
        ));
    }
    let filename = safe_filename(&body.filename);
    let content_type = body.content_type.clone().unwrap_or_else(|| {
        MimeGuess::from_path(&filename)
            .first_or_octet_stream()
            .to_string()
    });
    if !state.config.allow_non_image && !content_type.starts_with("image/") {
        return Err(api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "只允许上传图片文件",
        ));
    }
    if let (Some(auth), Some(identity)) = (state.auth.as_ref(), identity.as_ref()) {
        auth.reserve_quota(identity.user.id, body.size)?;
    }
    let key = format!(
        "{}{}{}/{}-{}",
        identity
            .as_ref()
            .map(|v| format!("users/{}/", v.user.id))
            .unwrap_or_default(),
        Utc::now().format("%Y/%m/%d"),
        "",
        Uuid::new_v4(),
        filename
    );
    let mut metadata = std::collections::HashMap::from([
        ("size".to_owned(), body.size.to_string()),
        ("filename".to_owned(), filename.clone()),
    ]);
    if let Some(digest) = &body.sha256 {
        metadata.insert("sha256".into(), digest.clone());
    }
    if let Some(user_id) = identity.as_ref().map(|v| v.user.id) {
        metadata.insert("owner-id".into(), user_id.to_string());
    }
    let upload_id = match state
        .storage
        .create_multipart_upload(&key, &content_type, metadata)
        .await
    {
        Ok(id) => id,
        Err(error) => {
            if let (Some(auth), Some(identity)) = (state.auth.as_ref(), identity.as_ref()) {
                auth.release_quota(identity.user.id, body.size);
            }
            return Err(error);
        }
    };
    if let Err(error) = state.catalog.create_multipart_session(&MultipartSession {
        upload_id: upload_id.clone(),
        key: key.clone(),
        owner_id: identity.as_ref().map(|v| v.user.id),
        filename,
        content_type,
        size: body.size as i64,
        sha256: body.sha256,
    }) {
        let _ = state.storage.abort_multipart_upload(&key, &upload_id).await;
        if let (Some(auth), Some(identity)) = (state.auth.as_ref(), identity.as_ref()) {
            auth.release_quota(identity.user.id, body.size);
        }
        return Err(catalog_failure(error));
    }
    Ok(Json(
        json!({"upload_id": upload_id, "key": key, "chunk_size": state.config.multipart_chunk_bytes}),
    ))
}

pub async fn multipart_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(upload_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let identity = upload_identity(&state, &headers)?;
    let session = state
        .catalog
        .multipart_session(&upload_id)
        .map_err(catalog_failure)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期"))?;
    if !multipart_owner_matches(&session, identity.as_ref()) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "不能访问其他账户的分片上传",
        ));
    }
    let parts = state
        .storage
        .list_multipart_parts(&session.key, &upload_id)
        .await?;
    Ok(Json(
        json!({"upload_id": upload_id, "key": session.key, "size": session.size, "parts": parts.iter().map(|part| json!({"part_number": part.part_number, "etag": part.etag, "size": part.size})).collect::<Vec<_>>()}),
    ))
}

pub async fn multipart_part(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((upload_id, part_number)): Path<(String, i32)>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let identity = upload_identity(&state, &headers)?;
    let session = state
        .catalog
        .multipart_session(&upload_id)
        .map_err(catalog_failure)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期"))?;
    if !multipart_owner_matches(&session, identity.as_ref()) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "不能访问其他账户的分片上传",
        ));
    }
    if body.is_empty() || body.len() as u64 > state.config.multipart_chunk_bytes as u64 {
        return Err(api_error(StatusCode::BAD_REQUEST, "分片大小无效"));
    }
    let last_part = ((session.size as u64 + state.config.multipart_chunk_bytes as u64 - 1)
        / state.config.multipart_chunk_bytes as u64) as i32;
    if part_number != last_part && body.len() < 5 * 1024 * 1024 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "非最后分片至少需要 5 MiB",
        ));
    }
    let part = state
        .storage
        .upload_multipart_part(&session.key, &upload_id, part_number, body)
        .await?;
    Ok(Json(
        json!({"part_number": part.part_number, "etag": part.etag, "size": part.size}),
    ))
}

pub async fn multipart_abort(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(upload_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let identity = upload_identity(&state, &headers)?;
    let session = state
        .catalog
        .multipart_session(&upload_id)
        .map_err(catalog_failure)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期"))?;
    if !multipart_owner_matches(&session, identity.as_ref()) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "不能取消其他账户的分片上传",
        ));
    }
    let result = state
        .storage
        .abort_multipart_upload(&session.key, &upload_id)
        .await;
    let _ = state.catalog.delete_multipart_session(&upload_id);
    if let (Some(auth), Some(owner)) = (state.auth.as_ref(), session.owner_id) {
        auth.release_quota(owner, session.size.max(0) as u64);
    }
    result?;
    Ok(Json(json!({"aborted": true})))
}

pub async fn multipart_complete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(upload_id): Path<String>,
    Json(body): Json<MultipartCompleteRequest>,
) -> ApiResult<Json<ImageItem>> {
    let identity = upload_identity(&state, &headers)?;
    let session = state
        .catalog
        .multipart_session(&upload_id)
        .map_err(catalog_failure)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期"))?;
    if !multipart_owner_matches(&session, identity.as_ref()) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "不能完成其他账户的分片上传",
        ));
    }
    let parts = select_multipart_parts(
        state
            .storage
            .list_multipart_parts(&session.key, &upload_id)
            .await?,
        &body.parts,
        session.size,
    )?;
    state
        .storage
        .complete_multipart_upload(&session.key, &upload_id, &parts)
        .await?;
    let bytes = match state.storage.get_object(&session.key).await {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = state.storage.delete(&session.key).await;
            let _ = state.catalog.delete_multipart_session(&upload_id);
            if let (Some(auth), Some(owner)) = (state.auth.as_ref(), session.owner_id) {
                auth.release_quota(owner, session.size.max(0) as u64);
            }
            return Err(error);
        }
    };
    let digest = sha256_digest(&bytes);
    if !state.config.allow_non_image && image::load_from_memory(&bytes).is_err() {
        let _ = state.storage.delete(&session.key).await;
        let _ = state.catalog.delete_multipart_session(&upload_id);
        if let (Some(auth), Some(owner)) = (state.auth.as_ref(), session.owner_id) {
            auth.release_quota(owner, session.size.max(0) as u64);
        }
        return Err(api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "文件内容不是有效图片",
        ));
    }
    if state.auth.is_none() {
        if let Some(existing) = state.storage.find_by_sha256(&digest).await? {
            let _ = state.storage.delete(&session.key).await;
            let _ = state.catalog.delete_multipart_session(&upload_id);
            let item = ImageItem {
                key: existing.key,
                size: existing.size,
                uploaded_at: existing.uploaded_at,
                content_type: existing.content_type,
                width: existing.width,
                height: existing.height,
                ..Default::default()
            };
            return Ok(Json(item.with_links(&state.storage, true)));
        }
    }
    let decoded = image::load_from_memory(&bytes).ok();
    let dimensions = decoded.as_ref().map(GenericImageView::dimensions);
    let content_type = image_media_type(&bytes)
        .unwrap_or(&session.content_type)
        .to_owned();
    let uploaded_at = Utc::now().to_rfc3339();
    let moderation_status = if moderation::configured(&state.config) {
        "pending"
    } else {
        "approved"
    };
    if state.config.moderation_sync && moderation::configured(&state.config) {
        let status = moderation::notify(
            state.config.clone(),
            moderation::ModerationPayload {
                event: "upload",
                key: &session.key,
                sha256: &digest,
                size: session.size,
                content_type: &content_type,
                width: dimensions.map(|v| v.0),
                height: dimensions.map(|v| v.1),
            },
        )
        .await
        .map_err(|error| {
            api_error(
                StatusCode::BAD_GATEWAY,
                format!("内容审核钩子失败: {error}"),
            )
        })?;
        if status == moderation::ModerationStatus::Rejected {
            let _ = state.storage.delete(&session.key).await;
            let _ = state.catalog.delete_multipart_session(&upload_id);
            if let (Some(auth), Some(owner)) = (state.auth.as_ref(), session.owner_id) {
                auth.release_quota(owner, session.size.max(0) as u64);
            }
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "图片未通过内容审核",
            ));
        }
    }
    state
        .catalog
        .upsert_uploaded(&DiscoveredMedia {
            key: session.key.clone(),
            owner_id: session.owner_id,
            filename: session.filename.clone(),
            uploaded_at: uploaded_at.clone(),
            size: session.size,
            content_type: content_type.clone(),
            width: dimensions.map(|v| v.0),
            height: dimensions.map(|v| v.1),
        })
        .map_err(catalog_failure)?;
    if moderation::configured(&state.config) {
        state
            .catalog
            .set_moderation_status(&session.key, moderation_status)
            .map_err(catalog_failure)?;
    }
    let job = state
        .transcode
        .as_ref()
        .and_then(|queue| queue.enqueue_thumbnail(&session.key).ok());
    let _ = state.catalog.delete_multipart_session(&upload_id);
    if let (Some(auth), Some(owner)) = (state.auth.as_ref(), session.owner_id) {
        auth.audit(
            Some(owner),
            "upload",
            json!({"key": session.key, "bytes": session.size}),
        );
    }
    if moderation::configured(&state.config) && !state.config.moderation_sync {
        let config = state.config.clone();
        let catalog = state.catalog.clone();
        tokio::spawn(moderation::notify_async(
            config,
            catalog,
            session.key.clone(),
            digest.clone(),
            session.size,
            content_type.clone(),
            dimensions.map(|v| v.0),
            dimensions.map(|v| v.1),
        ));
    }
    if let Some(purge) = &state.purge {
        purge.invalidate(&state.storage, &session.key, Change::Upsert);
    }
    let mut item = ImageItem {
        key: session.key,
        size: session.size,
        uploaded_at,
        content_type,
        width: dimensions.map(|v| v.0),
        height: dimensions.map(|v| v.1),
        moderation_status: moderation::configured(&state.config).then(|| moderation_status.into()),
        ..Default::default()
    };
    item.transcode_status = job.and_then(|_| {
        state
            .transcode
            .as_ref()
            .and_then(|queue| queue.status_for(&item.key).ok())
            .flatten()
    });
    Ok(Json(item.with_links(&state.storage, decoded.is_some())))
}
pub async fn list_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ImageQuery>,
) -> ApiResult<Json<Value>> {
    let identity = require_identity(&state, &headers)?;
    if let Some(auth) = state.auth.as_ref() {
        if !auth.allow_rate(
            "api",
            &identity
                .as_ref()
                .map(|value| value.user.id.to_string())
                .unwrap_or_else(|| rate_key(&headers)),
        ) {
            return Err(api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "接口请求过于频繁，请稍后再试",
            ));
        }
    }
    let client = state.storage.require_client("S3 未配置，图库暂不可用")?;
    let bucket = state.storage.bucket()?;
    let sort = normalize_sort(query.sort.as_deref());
    let search = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(40).clamp(1, 100);
    let cursor_filter = format!(
        "q={search}\u{1f}album={:?}\u{1f}tag={:?}\u{1f}folder={:?}",
        query.album, query.tag, query.folder
    );
    let boundary = decode_cursor(query.cursor.as_deref(), &cursor_filter, sort, limit)?;
    let objects = list_all_objects(client, bucket).await?;
    let owner_id = identity.as_ref().map(|value| value.user.id);
    let prefix = identity
        .as_ref()
        .map(|value| format!("users/{}/", value.user.id));
    let mut discovered = Vec::new();
    for object in objects {
        let Some(key) = object.key else { continue };
        if let Some(prefix) = &prefix {
            if !key.starts_with(prefix) {
                continue;
            }
        }
        if private_object_key(&key) {
            continue;
        }
        let size = object.size.unwrap_or(0);
        let uploaded_at = object
            .last_modified
            .map(|v| v.to_string())
            .unwrap_or_default();
        discovered.push(DiscoveredMedia {
            key: key.clone(),
            owner_id,
            filename: key.rsplit('/').next().unwrap_or("image").to_owned(),
            uploaded_at,
            size,
            content_type: MimeGuess::from_path(&key)
                .first_or_octet_stream()
                .to_string(),
            width: None,
            height: None,
        });
    }
    state
        .catalog
        .reconcile(owner_id, &discovered)
        .map_err(catalog_failure)?;
    let mut items: Vec<ImageItem> = state
        .catalog
        .list_media(
            owner_id,
            (!search.trim().is_empty()).then_some(search.as_str()),
            query.album,
            query.tag.as_deref(),
            query.folder.as_deref(),
        )
        .map_err(catalog_failure)?
        .into_iter()
        .map(|item| {
            let mut item = catalog_item(item);
            item.transcode_status = state
                .transcode
                .as_ref()
                .and_then(|queue| queue.status_for(&item.key).ok())
                .flatten();
            item
        })
        .collect();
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
    let page: Vec<_> = items[start..end]
        .iter()
        .cloned()
        .map(|item| item.with_links(&state.storage, true))
        .collect();
    let next_cursor = if end < items.len() {
        Some(encode_cursor(&items[end - 1], &cursor_filter, sort, limit))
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
    let identity = if state.auth.is_some() {
        require_write_identity(&state, &headers)?
    } else {
        if !authorized(&headers, &state.config) {
            return Err(api_error(
                StatusCode::UNAUTHORIZED,
                "删除未开放匿名访问，请提供 X-Upload-Token",
            ));
        }
        None
    };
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
        if let Some(user) = &identity {
            if !key.starts_with(&format!("users/{}/", user.user.id)) {
                return Err(api_error(StatusCode::FORBIDDEN, "不能删除其他账户的对象"));
            }
        }
        let object_size = state.storage.object_size(key).await;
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
        if let Err(error) = state.storage.delete_variants(key).await {
            error!(
                key,
                ?error,
                "variant cache delete failed after original deletion"
            );
        }
        if state.auth.is_none() {
            if let Some(digest) = digest {
                if let Err(error) = state.storage.delete_sha256_index(&digest).await {
                    error!(key, digest = %digest, ?error, "SHA-256 index delete failed after original deletion");
                }
            }
        }
        if let Err(error) = state
            .catalog
            .delete_media(key, identity.as_ref().map(|value| value.user.id))
        {
            error!(
                key,
                ?error,
                "catalog metadata delete failed after object deletion"
            );
        }
        if let Some(purge) = &state.purge {
            purge.invalidate(&state.storage, key, Change::Delete);
        }
        if let (Some(auth), Some(user_id)) = (
            state.auth.as_ref(),
            identity.as_ref().map(|value| value.user.id),
        ) {
            if let Some(object_size) = object_size {
                auth.release_quota(user_id, object_size as u64);
            }
            auth.audit(Some(user_id), "delete", json!({"key": key}));
        }
    }
    info!(count = body.keys.len(), "images deleted");
    Ok(Json(json!({ "deleted": body.keys.len() })))
}

pub async fn library(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<LibraryCatalog>> {
    let identity = require_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    state
        .catalog
        .library(identity.as_ref().map(|value| value.user.id))
        .map(Json)
        .map_err(catalog_failure)
}

pub async fn create_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CollectionRequest>,
) -> ApiResult<Json<Album>> {
    let identity = require_catalog_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    state
        .catalog
        .create_album(identity.as_ref().map(|value| value.user.id), &body.name)
        .map(Json)
        .map_err(map_catalog_write_error)
}

pub async fn delete_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let identity = require_catalog_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let deleted = state
        .catalog
        .delete_album(identity.as_ref().map(|value| value.user.id), id)
        .map_err(catalog_failure)?;
    Ok(Json(json!({"deleted": deleted})))
}

pub async fn create_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CollectionRequest>,
) -> ApiResult<Json<Tag>> {
    let identity = require_catalog_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    state
        .catalog
        .create_tag(identity.as_ref().map(|value| value.user.id), &body.name)
        .map(Json)
        .map_err(map_catalog_write_error)
}

pub async fn delete_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let identity = require_catalog_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let deleted = state
        .catalog
        .delete_tag(identity.as_ref().map(|value| value.user.id), id)
        .map_err(catalog_failure)?;
    Ok(Json(json!({"deleted": deleted})))
}

pub async fn organize_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> ApiResult<Json<Value>> {
    let identity = require_catalog_write_identity(&state, &headers)?;
    check_api_rate(&state, &headers, identity.as_ref())?;
    let count = state
        .catalog
        .organize(
            identity.as_ref().map(|value| value.user.id),
            &body.keys,
            body.album_id,
            body.clear_album,
            body.folder.as_deref(),
            body.tags.as_deref(),
            body.filename.as_deref(),
        )
        .map_err(map_catalog_write_error)?;
    Ok(Json(json!({"updated": count})))
}
#[derive(Debug, Default, Deserialize)]
pub struct VariantQuery {
    #[serde(alias = "width", alias = "max_width")]
    pub w: Option<String>,
    #[serde(alias = "height", alias = "max_height")]
    pub h: Option<String>,
    #[serde(alias = "quality")]
    pub q: Option<String>,
    #[serde(alias = "format")]
    pub f: Option<String>,
    pub thumbnail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VariantFormat {
    Webp,
    Jpeg,
    Png,
}

impl VariantFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::Webp => "image/webp",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct VariantSpec {
    width: Option<u32>,
    height: Option<u32>,
    quality: u8,
    format: VariantFormat,
}

const DEFAULT_VARIANT_QUALITY: u8 = 82;
const MAX_VARIANT_DIMENSION: u32 = 4096;
const MAX_VARIANT_PIXELS: u64 = 16_777_216;

impl VariantQuery {
    fn to_spec(&self, default_when_empty: bool) -> ApiResult<Option<VariantSpec>> {
        let has_parameters =
            self.w.is_some() || self.h.is_some() || self.q.is_some() || self.f.is_some();
        if !has_parameters && !default_when_empty {
            return Ok(None);
        }
        let width = parse_variant_dimension(self.w.as_deref(), "w")?;
        let height = parse_variant_dimension(self.h.as_deref(), "h")?;
        if let (Some(width), Some(height)) = (width, height) {
            if u64::from(width) * u64::from(height) > MAX_VARIANT_PIXELS {
                return Err(api_error(StatusCode::BAD_REQUEST, "变体尺寸过大"));
            }
        }
        let quality = self
            .q
            .as_deref()
            .map(|value| {
                value
                    .parse::<u8>()
                    .ok()
                    .filter(|value| (1..=100).contains(value))
                    .ok_or_else(|| {
                        api_error(StatusCode::BAD_REQUEST, "质量 q 必须是 1 到 100 之间的整数")
                    })
            })
            .transpose()?
            .unwrap_or(DEFAULT_VARIANT_QUALITY);
        let format = match self
            .f
            .as_deref()
            .unwrap_or("webp")
            .to_ascii_lowercase()
            .as_str()
        {
            "webp" => VariantFormat::Webp,
            "jpg" | "jpeg" => VariantFormat::Jpeg,
            "png" => VariantFormat::Png,
            _ => {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "格式 f 只支持 webp、jpeg 或 png",
                ))
            }
        };
        Ok(Some(VariantSpec {
            width,
            height,
            quality,
            format,
        }))
    }
}

fn parse_variant_dimension(value: Option<&str>, name: &str) -> ApiResult<Option<u32>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let parsed = value
        .parse::<u32>()
        .ok()
        .filter(|value| (1..=MAX_VARIANT_DIMENSION).contains(value));
    parsed.map(Some).ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            format!("尺寸 {name} 必须是 1 到 {MAX_VARIANT_DIMENSION} 之间的整数"),
        )
    })
}

fn variant_key(key: &str, spec: VariantSpec) -> String {
    format!(
        "{}{}x{}-q{}.{ext}",
        variant_prefix(key),
        spec.width.unwrap_or(0),
        spec.height.unwrap_or(0),
        spec.quality,
        ext = spec.format.extension()
    )
}

fn private_object_key(key: &str) -> bool {
    ["_thumbs/", "_index/", "_variants/"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

#[cfg_attr(not(test), allow(dead_code))]
fn encode_variant(source: &[u8], spec: VariantSpec) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(source).map_err(|_| "原图不是有效图片".to_owned())?;
    let image = resize_variant(image, spec.width, spec.height);
    let (width, height) = image.dimensions();
    let mut output = Cursor::new(Vec::new());
    match spec.format {
        VariantFormat::Webp => {
            let rgba = image.to_rgba8();
            let mut encoder = image_webp::WebPEncoder::new(&mut output);
            let mut params = image_webp::EncoderParams::default();
            params.use_lossy = true;
            params.lossy_quality = spec.quality;
            encoder.set_params(params);
            encoder
                .encode(rgba.as_raw(), width, height, image_webp::ColorType::Rgba8)
                .map_err(|error| format!("WebP 编码失败: {error}"))?;
        }
        VariantFormat::Jpeg => {
            let rgb = image.to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, spec.quality)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|error| format!("JPEG 编码失败: {error}"))?;
        }
        VariantFormat::Png => {
            let rgba = image.to_rgba8();
            let compression = if spec.quality >= 80 {
                image::codecs::png::CompressionType::Best
            } else if spec.quality <= 35 {
                image::codecs::png::CompressionType::Fast
            } else {
                image::codecs::png::CompressionType::Default
            };
            image::codecs::png::PngEncoder::new_with_quality(
                &mut output,
                compression,
                image::codecs::png::FilterType::Adaptive,
            )
            .write_image(rgba.as_raw(), width, height, ExtendedColorType::Rgba8)
            .map_err(|error| format!("PNG 编码失败: {error}"))?;
        }
    }
    Ok(output.into_inner())
}

pub(crate) fn encode_variant_with_watermark(
    source: &[u8],
    spec: VariantSpec,
    config: &AppConfig,
) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(source).map_err(|_| "原图不是有效图片".to_owned())?;
    let image = resize_variant(image, spec.width, spec.height);
    let image = if transcode::watermark_enabled(config, true) {
        transcode::apply_watermark(image, config).map_err(|error| error.to_string())?
    } else {
        image
    };
    encode_dynamic_variant(image, spec)
}

fn encode_dynamic_variant(image: DynamicImage, spec: VariantSpec) -> Result<Vec<u8>, String> {
    let (width, height) = image.dimensions();
    let mut output = Cursor::new(Vec::new());
    match spec.format {
        VariantFormat::Webp => {
            let rgba = image.to_rgba8();
            let mut encoder = image_webp::WebPEncoder::new(&mut output);
            let mut params = image_webp::EncoderParams::default();
            params.use_lossy = true;
            params.lossy_quality = spec.quality;
            encoder.set_params(params);
            encoder
                .encode(rgba.as_raw(), width, height, image_webp::ColorType::Rgba8)
                .map_err(|error| format!("WebP 编码失败: {error}"))?;
        }
        VariantFormat::Jpeg => {
            let rgb = image.to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, spec.quality)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|error| format!("JPEG 编码失败: {error}"))?;
        }
        VariantFormat::Png => {
            let rgba = image.to_rgba8();
            image::codecs::png::PngEncoder::new_with_quality(
                &mut output,
                image::codecs::png::CompressionType::Default,
                image::codecs::png::FilterType::Adaptive,
            )
            .write_image(rgba.as_raw(), width, height, ExtendedColorType::Rgba8)
            .map_err(|error| format!("PNG 编码失败: {error}"))?;
        }
    }
    Ok(output.into_inner())
}

fn resize_variant(image: DynamicImage, width: Option<u32>, height: Option<u32>) -> DynamicImage {
    let (source_width, source_height) = image.dimensions();
    let max_width = width.unwrap_or(source_width).min(source_width);
    let max_height = height.unwrap_or(source_height).min(source_height);
    let scale = (f64::from(max_width) / f64::from(source_width))
        .min(f64::from(max_height) / f64::from(source_height))
        .min(1.0);
    if scale >= 1.0 {
        return image;
    }
    let target_width = (f64::from(source_width) * scale).round().max(1.0) as u32;
    let target_height = (f64::from(source_height) * scale).round().max(1.0) as u32;
    image.resize(
        target_width,
        target_height,
        image::imageops::FilterType::Lanczos3,
    )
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
    config.allow_anonymous_upload || upload_token_valid(headers, config)
}

fn upload_token_valid(headers: &HeaderMap, config: &AppConfig) -> bool {
    let Some(expected) = &config.upload_token else {
        return false;
    };
    headers
        .get("x-upload-token")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == expected)
}

fn rate_key(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("shared")
        .to_owned()
}

fn check_api_rate(
    state: &AppState,
    headers: &HeaderMap,
    identity: Option<&Identity>,
) -> ApiResult<()> {
    if let Some(auth) = state.auth.as_ref() {
        let key = identity
            .map(|value| value.user.id.to_string())
            .unwrap_or_else(|| rate_key(headers));
        if !auth.allow_rate("api", &key) {
            return Err(api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "接口请求过于频繁，请稍后再试",
            ));
        }
    }
    Ok(())
}

fn require_identity(state: &AppState, headers: &HeaderMap) -> ApiResult<Option<Identity>> {
    state
        .auth
        .as_ref()
        .map(|auth| auth.identity_from_headers(headers))
        .unwrap_or(Ok(None))
        .and_then(|identity| {
            if state.auth.is_some() && identity.is_none() {
                Err(api_error(
                    StatusCode::UNAUTHORIZED,
                    "请先登录或提供 Bearer API Token",
                ))
            } else {
                Ok(identity)
            }
        })
}

fn require_write_identity(state: &AppState, headers: &HeaderMap) -> ApiResult<Option<Identity>> {
    let identity = require_identity(state, headers)?;
    if let (Some(auth), Some(identity)) = (state.auth.as_ref(), identity.as_ref()) {
        if !auth.csrf_valid(identity, headers) {
            return Err(api_error(StatusCode::FORBIDDEN, "缺少或无效的 CSRF Token"));
        }
    }
    Ok(identity)
}

fn require_catalog_write_identity(
    state: &AppState,
    headers: &HeaderMap,
) -> ApiResult<Option<Identity>> {
    let identity = require_write_identity(state, headers)?;
    if identity.is_none() && !authorized(headers, &state.config) {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "整理操作未开放匿名访问，请提供 X-Upload-Token",
        ));
    }
    Ok(identity)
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

fn catalog_failure(error: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    error!(%error, "catalog operation failed");
    api_error(StatusCode::INTERNAL_SERVER_ERROR, "元数据存储暂不可用")
}

fn map_catalog_write_error(error: anyhow::Error) -> (StatusCode, Json<Value>) {
    let message = error.to_string();
    if message.contains("不能为空")
        || message.contains("无效")
        || message.contains("不存在")
        || message.contains("不能同时")
        || message.contains("批量改名")
    {
        api_error(StatusCode::BAD_REQUEST, message)
    } else if message.contains("UNIQUE") || message.contains("constraint") {
        api_error(StatusCode::CONFLICT, "名称已存在")
    } else {
        catalog_failure(message)
    }
}

fn catalog_item(item: CatalogMedia) -> ImageItem {
    ImageItem {
        key: item.key,
        size: item.size,
        uploaded_at: item.uploaded_at,
        content_type: item.content_type,
        width: item.width,
        height: item.height,
        filename: Some(item.filename),
        album_id: item.album_id,
        album: item.album,
        folder: item.folder,
        tags: item.tags,
        moderation_status: Some(item.moderation_status),
        ..Default::default()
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
            ..Default::default()
        };
        let cursor = encode_cursor(&item, "holiday", "largest", 40);
        let boundary = decode_cursor(Some(&cursor), "holiday", "largest", 40)
            .unwrap()
            .expect("cursor boundary");
        assert_eq!(boundary.key, "last.png");
        assert!(decode_cursor(Some(&cursor), "other", "largest", 40).is_err());
        assert!(decode_cursor(Some(&cursor), "holiday", "largest", 20).is_err());
        assert!(decode_cursor(Some("broken"), "holiday", "largest", 40).is_err());
        let filtered =
            "q=holiday\u{1f}album=Some(7)\u{1f}tag=Some(海边)\u{1f}folder=Some(2026/trip)";
        let filtered_cursor = encode_cursor(&item, filtered, "newest", 40);
        assert!(decode_cursor(
            Some(&filtered_cursor),
            "q=holiday\u{1f}album=Some(8)\u{1f}tag=Some(海边)\u{1f}folder=Some(2026/trip)",
            "newest",
            40,
        )
        .is_err());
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
                ..Default::default()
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
                ..Default::default()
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

    #[test]
    fn variant_parameters_are_bounded_and_default_to_webp() {
        let query = VariantQuery {
            w: Some("1200".into()),
            h: Some("900".into()),
            q: Some("80".into()),
            ..Default::default()
        };
        let spec = query.to_spec(false).unwrap().unwrap();
        assert_eq!(spec.format, VariantFormat::Webp);
        assert_eq!(spec.quality, 80);
        assert!(VariantQuery {
            w: Some("4097".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_err());
        assert!(VariantQuery {
            w: Some("4096".into()),
            h: Some("4096".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_ok());
        assert!(VariantQuery {
            w: Some("4096".into()),
            h: Some("4095".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_ok());
        assert!(VariantQuery {
            f: Some("avif".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_err());
    }

    #[test]
    fn variants_resize_without_upscaling_and_encode_webp() {
        let source = DynamicImage::new_rgb8(800, 400);
        let mut source_bytes = Cursor::new(Vec::new());
        source
            .write_to(&mut source_bytes, ImageFormat::Png)
            .expect("source should encode");
        let bytes = encode_variant(
            source_bytes.get_ref(),
            VariantSpec {
                width: Some(120),
                height: Some(120),
                quality: 80,
                format: VariantFormat::Webp,
            },
        )
        .expect("variant should encode");
        let decoded = image::load_from_memory(&bytes).expect("variant should decode");
        assert_eq!(decoded.dimensions(), (120, 60));
        assert_eq!(image_media_type(&bytes), Some("image/webp"));
        let unchanged = resize_variant(source.clone(), Some(1200), Some(1200));
        assert_eq!(unchanged.dimensions(), (800, 400));
    }

    #[test]
    fn multipart_parts_are_sorted_and_must_cover_the_whole_object() {
        let parts = vec![
            MultipartPart {
                part_number: 2,
                etag: "b".into(),
                size: 3,
            },
            MultipartPart {
                part_number: 1,
                etag: "a".into(),
                size: 5,
            },
        ];
        let selected = select_multipart_parts(parts, &[], 8).expect("parts should merge");
        assert_eq!(
            selected
                .iter()
                .map(|part| part.part_number)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(select_multipart_parts(
            vec![MultipartPart {
                part_number: 2,
                etag: "b".into(),
                size: 3
            }],
            &[],
            3,
        )
        .is_err());
        assert!(select_multipart_parts(
            vec![
                MultipartPart {
                    part_number: 1,
                    etag: "a".into(),
                    size: 5
                },
                MultipartPart {
                    part_number: 3,
                    etag: "c".into(),
                    size: 3
                },
            ],
            &[],
            8,
        )
        .is_err());
    }
}
