use super::{
    variant::{encode_variant, VariantQuery, VariantSpec},
    AppState,
};
use crate::{
    catalog::PreviewState,
    error::{api_error, catalog_failure, missing, ApiResult},
    keys::legacy_thumbnail_source,
    model::Media,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use uuid::Uuid;

pub async fn direct_link(
    State(state): State<AppState>,
    method: Method,
    Path(path): Path<String>,
    Query(query): Query<VariantQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    deliver(&state, method, &path, query, false, headers).await
}

pub async fn image_variant(
    State(state): State<AppState>,
    method: Method,
    Path(path): Path<String>,
    Query(query): Query<VariantQuery>,
) -> ApiResult<Response> {
    deliver(&state, method, &path, query, true, HeaderMap::new()).await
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
    headers: HeaderMap,
) -> ApiResult<Response> {
    state.storage.ensure_configured("S3 未配置，媒体暂不可用")?;
    let old_thumbnail = legacy_thumbnail_source(path);
    let item = resolve(state, old_thumbnail.unwrap_or(path))?;
    if !item.approved() {
        return Err(missing());
    }
    let blob = &item.blob;
    let key = &blob.key;
    let spec = query.to_spec(variant)?;
    if spec.is_some() && !blob.can_transform() {
        return Err(api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "只有可解码的图片支持变体",
        ));
    }
    let thumb = !variant && (query.thumbnail.as_deref() == Some("1") || old_thumbnail.is_some());
    let preview_state = if thumb {
        Some(state.catalog.preview_state(key).map_err(catalog_failure)?)
    } else {
        None
    };
    if thumb {
        if !blob.can_thumbnail() || preview_state == Some(PreviewState::Failed) {
            return Err(missing());
        }
        if blob.preview_hash.is_none() && key.starts_with(crate::keys::DIRECT_PREFIX) {
            if preview_state == Some(PreviewState::Missing) {
                state.ensure_thumbnail(blob);
            }
            return Err(missing());
        }
    }
    // Server-generated thumbnails already have the variant watermark. A
    // browser preview only needs it at delivery, never during finalize.
    let mark_preview = thumb
        && blob.preview_hash.is_some()
        && blob.can_transform()
        && state.config.watermark.variants_enabled();
    let mut response = if let Some(spec) = spec {
        deliver_variant(state, key, spec).await?
    } else if thumb && !mark_preview {
        match state
            .storage
            .deliver(&blob.thumbnail_key(), "image/webp", None)
            .await
        {
            Ok(response) => response,
            Err((StatusCode::NOT_FOUND, _)) => {
                state.ensure_thumbnail(blob);
                return Err(missing());
            }
            Err(error) => return Err(error),
        }
    } else if mark_preview || state.config.watermark.direct_enabled() && blob.can_transform() {
        let image = if mark_preview {
            state.storage.decode_preview(&blob.thumbnail_key()).await?
        } else {
            state.storage.decode_image(blob).await?
        };
        let config = state.config.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            let image = config
                .watermark
                .apply(image)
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
        // Only an unmodified original has the blob's byte offsets. Range
        // never bypasses watermarking or selects an unrelated representation.
        let range = if method == Method::GET && headers.contains_key(header::RANGE) {
            let Some(range) = single_range(&headers, blob.size as u64) else {
                return Ok((
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [
                        (header::ACCEPT_RANGES, "bytes".to_owned()),
                        (header::CONTENT_RANGE, format!("bytes */{}", blob.size)),
                    ],
                )
                    .into_response());
            };
            Some(range)
        } else {
            None
        };
        let mut response = state
            .storage
            .deliver(key, &blob.content_type, range)
            .await?;
        response
            .headers_mut()
            .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        response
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

fn single_range(headers: &HeaderMap, size: u64) -> Option<std::ops::Range<u64>> {
    let mut values = headers.get_all(header::RANGE).iter();
    let (unit, span) = values.next()?.to_str().ok()?.split_once('=')?;
    if values.next().is_some() || !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let last = size.checked_sub(1)?;
    let (start, end) = span.split_once('-')?;
    fn number(s: &str) -> Option<u64> {
        if s.starts_with('+') {
            return None;
        }
        s.parse().ok()
    }
    let (start, end) = match (start, end) {
        ("", suffix) => (size.saturating_sub(number(suffix)?), last),
        (start, "") => (number(start)?, last),
        (start, end) => (number(start)?, number(end)?.min(last)),
    };
    (start <= end).then_some(start..end + 1)
}

async fn deliver_variant(state: &AppState, key: &str, spec: VariantSpec) -> ApiResult<Response> {
    let storage = &state.storage;
    let cache_key = spec.cache_key(key);
    match storage
        .deliver(&cache_key, spec.format.content_type(), None)
        .await
    {
        Err((StatusCode::NOT_FOUND, _)) => {}
        result => return result,
    }
    let _guard = state.catalog.lock_write(key.to_owned()).await;
    let blob = state
        .catalog
        .source(key)
        .map_err(catalog_failure)?
        .ok_or_else(missing)?;
    let image = storage.decode_image(&blob).await?;
    let config = state.config.clone();
    let encoded =
        tokio::task::spawn_blocking(move || encode_variant(image, spec, &config.watermark))
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "生成图片变体失败"))?
            .map_err(|error| api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, error))?;
    let bytes = Bytes::from(encoded);
    let kind = spec.format.content_type();
    storage.put(&cache_key, bytes.clone(), kind).await?;
    Ok(([(header::CONTENT_TYPE, kind)], bytes).into_response())
}
