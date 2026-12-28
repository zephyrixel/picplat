use super::{media, verify_management, AppState};
use crate::{
    av,
    error::{api_error, bad_request, catalog_failure, missing, ApiResult},
    format,
    model::{digest, Blob, Kind, Media, Metadata, ModerationStatus},
    moderation::{self, ModerationPayload},
    purge::Change,
};
use axum::{
    body::Bytes,
    extract::{Multipart, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

pub async fn upload(State(state): State<AppState>, mut form: Multipart) -> ApiResult<Json<Value>> {
    let mut meta = Metadata::default();
    let mut file = None;
    let mut name = None;
    let invalid =
        |err: axum::extract::multipart::MultipartError| api_error(err.status(), "无法解析上传表单");
    while let Some(field) = form.next_field().await.map_err(invalid)? {
        match field.name() {
            Some("file") => {
                if file.is_some() {
                    return Err(bad_request("一次只能上传一个文件"));
                }
                meta.display_name = field.file_name().unwrap_or("file").to_owned();
                file = Some(field.bytes().await.map_err(invalid)?);
            }
            Some("display_name") => name = Some(field.text().await.map_err(invalid)?),
            Some("visibility") => {
                let value = field.text().await.map_err(invalid)?;
                meta.visibility = serde_json::from_value(Value::String(value))
                    .map_err(|_| bad_request("visibility 必须是 public 或 unlisted"))?;
            }
            Some("tags") => {
                let text = field.text().await.map_err(invalid)?;
                if text.trim_start().starts_with('[') {
                    meta.tags.extend(
                        serde_json::from_str::<Vec<String>>(&text)
                            .map_err(|_| bad_request("tags 格式无效"))?,
                    );
                } else if !text.is_empty() {
                    meta.tags.extend(text.split(',').map(str::to_owned));
                }
            }
            _ => {}
        }
    }
    if let Some(name) = name {
        meta.display_name = name;
    }
    let bytes = file
        .filter(|b| !b.is_empty())
        .ok_or_else(|| bad_request("未找到文件字段 file"))?;
    receive(&state, meta.clean().map_err(bad_request)?, bytes).await
}

pub(super) async fn receive(
    state: &AppState,
    meta: Metadata,
    bytes: Bytes,
) -> ApiResult<Json<Value>> {
    let config = state.config.clone();
    let (blob, bytes) = tokio::task::spawn_blocking(move || {
        let unsupported = || {
            api_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "无法识别或不支持的媒体文件",
            )
        };
        let format = format::sniff(&bytes).ok_or_else(unsupported)?;
        check_size(&config, format.kind, bytes.len() as u64)?;
        Blob::prepare(bytes, format).map_err(|_| unsupported())
    })
    .await
    .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "媒体处理失败"))??;
    publish(state, meta, blob, Some(bytes)).await
}

pub(super) fn check_size(
    config: &crate::config::AppConfig,
    kind: Kind,
    size: u64,
) -> ApiResult<()> {
    if size > config.max_bytes(kind) {
        return Err(api_error(StatusCode::PAYLOAD_TOO_LARGE, "文件超过大小限制"));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Instant {
    source_id: String,
    #[serde(flatten)]
    meta: Metadata,
}

// Receipt-based reuse remains available even when the deployment disables
// direct upload and digest-based discovery.
pub async fn instant(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Instant>,
) -> ApiResult<Json<Value>> {
    let source = state.media(&body.source_id)?;
    verify_management(&headers, &source)?;
    if !source.approved() || format::kind_for(&source.blob.content_type) != Some(source.blob.kind) {
        return Err(missing());
    }
    check_size(&state.config, source.blob.kind, source.blob.size as u64)?;
    publish(
        &state,
        body.meta.clean().map_err(bad_request)?,
        source.blob,
        None,
    )
    .await
}

async fn review(state: &AppState, item: &Media) -> anyhow::Result<ModerationStatus> {
    if !moderation::configured(&state.config) {
        return Ok(ModerationStatus::Approved);
    }
    let b = &item.blob;
    moderation::notify(
        state.config.clone(),
        ModerationPayload {
            event: "upload",
            get_url: Some(
                state
                    .storage
                    .presign_get(&b.key)
                    .await
                    .map_err(crate::storage::s3_error)?,
            ),
            key: &b.key,
            sha256: &b.sha256,
            size: b.size,
            content_type: &b.content_type,
            kind: b.kind,
            duration: b.duration,
            width: b.width,
            height: b.height,
        },
    )
    .await
}

async fn publish(
    state: &AppState,
    meta: Metadata,
    mut blob: Blob,
    bytes: Option<Bytes>,
) -> ApiResult<Json<Value>> {
    let _guard = state.catalog.lock_write(blob.key.clone()).await;
    let existing = state.catalog.blob(&blob.sha256).map_err(catalog_failure)?;
    let fresh = existing.is_none();
    let audio = bytes
        .as_ref()
        .filter(|_| {
            blob.kind == Kind::Audio
                && existing
                    .as_ref()
                    .is_none_or(|stored| !stored.key.starts_with(crate::keys::DIRECT_PREFIX))
        })
        .cloned();
    if let Some(stored) = existing {
        blob = stored;
    } else {
        let bytes = bytes.ok_or_else(missing)?;
        if blob.kind != Kind::Image {
            if let Err(error) = av::probe(&mut blob, &bytes).await {
                tracing::debug!(%error, "media metadata unavailable");
            }
        }
        state.storage.save_blob(&blob, bytes).await?;
    }
    let key = blob.key.clone();
    let result = commit(state, meta, blob, fresh, audio).await;
    if fresh && result.is_err() {
        let _ = state.storage.delete(&key).await;
    }
    result
}

// Caller holds the blob lock. All paths issue independent receipts and run
// the same moderation, manifest and catalog publication steps.
pub(super) async fn commit(
    state: &AppState,
    meta: Metadata,
    blob: Blob,
    enqueue: bool,
    audio: Option<Bytes>,
) -> ApiResult<Json<Value>> {
    let token = super::issue_token()?;
    let mut item = Media::new(blob, meta);
    item.management_token_hash = Some(digest(token.as_bytes()));
    let deferred = moderation::configured(&state.config) && !state.config.moderation_sync;
    let status = if deferred {
        ModerationStatus::Pending
    } else {
        review(state, &item)
            .await
            .map_err(|_| api_error(StatusCode::BAD_GATEWAY, "内容审核钩子失败"))?
    };
    if status == ModerationStatus::Rejected {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "媒体未通过内容审核",
        ));
    }
    item.moderation_status = status;
    state.storage.save_manifest(&item).await?;
    if let Err(e) = state.catalog.insert(&item) {
        let _ = state.storage.delete(&item.manifest_key()).await;
        return Err(catalog_failure(e));
    }
    let thumbnail = match audio {
        Some(source) => state.transcode.audio_thumbnail(&item.blob, source).await,
        None if enqueue => state.transcode.enqueue_thumbnail(&item.blob),
        None => Ok(()),
    };
    if let Err(e) = thumbnail {
        warn!(%e, "thumbnail unavailable");
    }
    state.invalidate(&item, Change::Upsert);
    let response = json!({"media":media::view(state,&item),"management_token":token});
    if deferred {
        let state = state.clone();
        tokio::spawn(async move {
            let Ok(status) = review(&state, &item).await else {
                warn!(id=%item.id, "moderation unavailable, leaving pending");
                return;
            };
            if state
                .edit(&item.id, |current| {
                    if current.moderation_status != ModerationStatus::Pending {
                        return Err(api_error(StatusCode::CONFLICT, "媒体审核状态已由站长裁决"));
                    }
                    current.moderation_status = status;
                    Ok(())
                })
                .await
                .is_err()
            {
                warn!(id=%item.id,"could not apply moderation result");
            }
        });
    }
    Ok(Json(response))
}
