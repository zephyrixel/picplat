use super::{
    check_api_rate, private_object_key, require_identity, require_write_identity,
    upload_token_valid, valid_object_key, variant_key, AppState, ImageItem, VariantQuery,
    VariantSpec,
};
use crate::{
    error::{api_error, ApiResult},
    links::encoded_key,
    storage::{thumbnail_key, Storage},
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

impl ImageItem {
    pub(super) fn with_links(mut self, storage: &Storage, has_thumbnail: bool) -> Self {
        let policy = &storage.config.links;
        let key = encoded_key(&self.key);
        let now = Utc::now().timestamp();
        let sign = |path: String| match &policy.signing {
            Some(signer) => signer.sign(&path, now + i64::from(signer.ttl)),
            None => path,
        };
        let original = sign(format!("/i/{key}"));
        self.url = storage.public_url(&original);
        self.variant_url = Some(storage.public_url(&sign(format!("/v/{key}"))));
        self.expires_at = policy.signing.as_ref().map(|s| now + i64::from(s.ttl));
        if policy.referers.is_some() {
            self.preview_url = Some(original);
        }
        if has_thumbnail {
            self.thumbnail_url = Some(if policy.protected() {
                // Same-origin previews still pass through both access checks.
                sign(format!("/i/{key}?thumbnail=1"))
            } else {
                storage.public_url(&format!("/i/{}", thumbnail_key(&key)))
            });
        }
        self
    }
}

fn check_key(key: &str, owner: Option<i64>) -> ApiResult<()> {
    if !valid_object_key(key) || private_object_key(key) {
        return Err(api_error(StatusCode::BAD_REQUEST, "非法对象键"));
    }
    if owner.is_some_and(|id| !key.starts_with(&format!("users/{id}/"))) {
        return Err(api_error(StatusCode::FORBIDDEN, "不能访问其他账户的对象"));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SignRequest {
    key: String,
    ttl_seconds: Option<u32>,
    #[serde(default)]
    variant: bool,
}

pub async fn sign_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<VariantQuery>,
    Json(body): Json<SignRequest>,
) -> ApiResult<Json<Value>> {
    let signer = state
        .config
        .links
        .signing
        .as_ref()
        .ok_or_else(|| api_error(StatusCode::NOT_IMPLEMENTED, "链接签名未启用"))?;
    let identity = require_write_identity(&state, &headers)?;
    if identity.is_none() && !upload_token_valid(&headers, &state.config) {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "签发链接需要 X-Upload-Token",
        ));
    }
    check_api_rate(&state, &headers, identity.as_ref())?;
    check_key(&body.key, identity.map(|v| v.user.id))?;
    let ttl = body.ttl_seconds.unwrap_or(signer.ttl);
    if !(1..=signer.ttl).contains(&ttl) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "有效期必须为正且不能超过配置的上限",
        ));
    }
    let key = encoded_key(&body.key);
    let path = match query.to_spec(body.variant)? {
        None => format!("/i/{key}"),
        Some(spec) => format!("/v/{key}?{}", spec.query_string()),
    };
    let expires = Utc::now().timestamp() + i64::from(ttl);
    let url = state.storage.public_url(&signer.sign(&path, expires));
    Ok(Json(json!({"url": url, "expires_at": expires})))
}

impl VariantSpec {
    fn query_string(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(w) = self.width {
            query.append_pair("w", &w.to_string());
        }
        if let Some(h) = self.height {
            query.append_pair("h", &h.to_string());
        }
        query.append_pair("q", &self.quality.to_string());
        query.append_pair("f", self.format.extension());
        query.finish()
    }
}

#[derive(Deserialize)]
pub struct StatsQuery {
    key: Option<String>,
}

pub async fn access_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<StatsQuery>,
) -> ApiResult<Json<Value>> {
    let stats = state
        .stats
        .as_ref()
        .ok_or_else(|| api_error(StatusCode::NOT_IMPLEMENTED, "访问统计未启用"))?;
    let identity = require_identity(&state, &headers)?;
    if identity.is_none() && !super::authorized(&headers, &state.config) {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "查询统计需要 X-Upload-Token",
        ));
    }
    check_api_rate(&state, &headers, identity.as_ref())?;
    let owner = identity.map(|v| v.user.id);
    if let Some(key) = &query.key {
        check_key(key, owner)?;
    }
    let counts = stats
        .read(query.key.clone(), owner)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "access statistics read failed");
            api_error(StatusCode::SERVICE_UNAVAILABLE, "访问统计暂不可用")
        })?;
    Ok(Json(json!({
        "key": query.key, "direct": counts.direct, "variant": counts.variant,
        "total": counts.direct + counts.variant
    })))
}

pub async fn direct_link(
    State(state): State<AppState>,
    method: Method,
    Path(key): Path<String>,
    Query(query): Query<VariantQuery>,
) -> ApiResult<Response> {
    check_key(&key, None)?;
    ensure_visible(&state, &key)?;
    if state.config.links.protected() && query.thumbnail.as_deref() == Some("1") {
        return state.storage.deliver(&thumbnail_key(&key)).await;
    }
    deliver_image(&state, method, key, query.to_spec(false)?).await
}

pub async fn image_variant(
    State(state): State<AppState>,
    method: Method,
    Path(key): Path<String>,
    Query(query): Query<VariantQuery>,
) -> ApiResult<Response> {
    check_key(&key, None)?;
    ensure_visible(&state, &key)?;
    deliver_image(&state, method, key, query.to_spec(true)?).await
}

async fn deliver_image(
    state: &AppState,
    method: Method,
    key: String,
    spec: Option<VariantSpec>,
) -> ApiResult<Response> {
    let response = if let Some(spec) = spec {
        deliver_variant(&state.storage, &key, spec).await?
    } else if crate::transcode::watermark_enabled(&state.config, false) {
        let source = state.storage.get_object(&key).await?;
        let config = state.config.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            let image = image::load_from_memory(&source)
                .map_err(|_| api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "原图不是有效图片"))?;
            let image = crate::transcode::apply_watermark(image, &config)
                .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
            let mut output = std::io::Cursor::new(Vec::new());
            image
                .write_to(&mut output, image::ImageFormat::WebP)
                .map_err(|error| {
                    api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("生成水印图片失败: {error}"),
                    )
                })?;
            Ok::<_, (StatusCode, axum::Json<Value>)>(output.into_inner())
        })
        .await
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("生成水印图片失败: {error}"),
            )
        })??;
        (
            [
                (header::CONTENT_TYPE, "image/webp"),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ],
            Bytes::from(bytes),
        )
            .into_response()
    } else {
        state.storage.deliver(&key).await?
    };
    if let Some(stats) = state.stats.as_ref().filter(|_| method == Method::GET) {
        stats.record(key, spec.is_some());
    }
    Ok(response)
}

fn ensure_visible(state: &AppState, key: &str) -> ApiResult<()> {
    match state.catalog.moderation_status(key) {
        Ok(Some(status)) if status != "approved" => {
            Err(api_error(StatusCode::NOT_FOUND, "图片正在审核或已被拒绝"))
        }
        Ok(_) => Ok(()),
        Err(error) => {
            tracing::warn!(%error, key, "读取审核状态失败");
            Err(api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "图片审核状态暂不可用",
            ))
        }
    }
}

async fn deliver_variant(storage: &Storage, key: &str, spec: VariantSpec) -> ApiResult<Response> {
    storage.require_client("S3 未配置，图片变体暂不可用")?;
    let cache_key = variant_key(key, spec);
    if storage.config.links.protected() {
        // A cache hit needs just one GET. Only a missing object requires encoding.
        match storage.deliver(&cache_key).await {
            Err((StatusCode::NOT_FOUND, _)) => {}
            result => return result,
        }
    } else if storage.object_exists(&cache_key).await {
        return storage.deliver(&cache_key).await;
    }

    let source = storage.get_object(key).await?;
    let config = storage.config.clone();
    let encoded = tokio::task::spawn_blocking(move || {
        super::encode_variant_with_watermark(&source, spec, &config)
    })
    .await
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("生成图片变体失败: {error}"),
        )
    })?
    .map_err(|error| api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, error))?;
    let bytes = Bytes::from(encoded);
    let kind = spec.format.content_type();
    storage.put(&cache_key, bytes.clone(), kind, None).await?;
    if storage.config.links.protected() {
        return Ok(([(header::CONTENT_TYPE, kind)], bytes).into_response());
    }
    storage.deliver(&cache_key).await
}
