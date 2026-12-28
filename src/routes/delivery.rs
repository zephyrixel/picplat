use super::{
    variant::{encode_variant_with_watermark, variant_key, VariantQuery, VariantSpec},
    AppState,
};
use crate::{
    error::{api_error, catalog_failure, missing, ApiResult},
    model::Media,
    storage::thumbnail_key,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use uuid::Uuid;

pub async fn direct_link(
    State(state): State<AppState>,
    method: Method,
    Path(path): Path<String>,
    Query(query): Query<VariantQuery>,
) -> ApiResult<Response> {
    deliver(&state, method, &path, query, false).await
}

pub async fn image_variant(
    State(state): State<AppState>,
    method: Method,
    Path(path): Path<String>,
    Query(query): Query<VariantQuery>,
) -> ApiResult<Response> {
    deliver(&state, method, &path, query, true).await
}

fn resolve(state: &AppState, path: &str) -> ApiResult<Media> {
    let id = path
        .rsplit_once('.')
        .filter(|(_, ext)| !ext.is_empty() && ext.bytes().all(|c| c.is_ascii_alphanumeric()))
        .map_or(path, |(id, _)| id);
    if Uuid::try_parse(id).is_ok() {
        if let Some(item) = state.catalog.get(id).map_err(catalog_failure)? {
            return Ok(item);
        }
    }
    state
        .catalog
        .legacy(path)
        .map_err(catalog_failure)?
        .ok_or_else(missing)
}

async fn deliver(
    state: &AppState,
    method: Method,
    path: &str,
    query: VariantQuery,
    variant: bool,
) -> ApiResult<Response> {
    state.storage.require_client("S3 未配置，图片暂不可用")?;
    let old_thumbnail = path
        .strip_prefix("_thumbs/")
        .and_then(|v| v.strip_suffix(".webp"));
    let item = resolve(state, old_thumbnail.unwrap_or(path))?;
    if !item.approved() {
        return Err(missing());
    }
    let key = &item.blob.key;
    let spec = query.to_spec(variant)?;
    let thumb = !variant && (query.thumbnail.as_deref() == Some("1") || old_thumbnail.is_some());
    let mut response = if thumb {
        state.storage.deliver(&thumbnail_key(key)).await?
    } else if let Some(spec) = spec {
        deliver_variant(state, key, spec).await?
    } else if crate::transcode::watermark_enabled(&state.config, false) && item.blob.width.is_some()
    {
        let source = state.storage.get_object(key).await?;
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
            Ok::<_, crate::error::ApiError>(output.into_inner())
        })
        .await
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("生成水印图片失败: {error}"),
            )
        })??;
        ([(header::CONTENT_TYPE, "image/webp")], Bytes::from(bytes)).into_response()
    } else {
        state.storage.deliver(key).await?
    };
    let disposition = if query.download.as_deref() == Some("1")
        || response.headers().contains_key(header::CONTENT_DISPOSITION)
    {
        "attachment"
    } else {
        "inline"
    };
    const ATTR: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'.')
        .remove(b'-')
        .remove(b'_')
        .remove(b'~');
    let name = utf8_percent_encode(&item.meta.display_name, ATTR);
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("{disposition}; filename*=UTF-8''{name}"))
            .expect("percent-encoded filename"),
    );
    // image_access overrides this with private, no-store for protected links.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    if let Some(stats) = state
        .stats
        .as_ref()
        .filter(|_| method == Method::GET && !thumb)
    {
        stats.record(item.id, spec.is_some());
    }
    Ok(response)
}

async fn deliver_variant(state: &AppState, key: &str, spec: VariantSpec) -> ApiResult<Response> {
    let storage = &state.storage;
    let cache_key = variant_key(key, spec);
    match storage.deliver(&cache_key).await {
        Err((StatusCode::NOT_FOUND, _)) => {}
        result => return result,
    }
    let _guard = state.catalog.writes.lock(key.to_owned()).await;
    if !state.catalog.has_source(key).map_err(catalog_failure)? {
        return Err(missing());
    }
    let source = storage.get_object(key).await?;
    let config = state.config.clone();
    let encoded =
        tokio::task::spawn_blocking(move || encode_variant_with_watermark(&source, spec, &config))
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "生成图片变体失败"))?
            .map_err(|error| api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, error))?;
    let bytes = Bytes::from(encoded);
    let kind = spec.format.content_type();
    storage.put(&cache_key, bytes.clone(), kind, None).await?;
    Ok(([(header::CONTENT_TYPE, kind)], bytes).into_response())
}
