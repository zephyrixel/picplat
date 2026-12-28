use super::{media, verify, AppState};
use crate::{
    av,
    error::{api_error, catalog_failure, missing, ApiResult},
    format,
    model::{digest, Blob, Kind, Media, Metadata},
    moderation::{self, ModerationPayload, ModerationStatus},
    purge::Change,
};
use axum::{
    body::Bytes,
    extract::{Multipart, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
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
                    return Err(api_error(StatusCode::BAD_REQUEST, "一次只能上传一个文件"));
                }
                meta.display_name = field.file_name().unwrap_or("file").to_owned();
                file = Some(field.bytes().await.map_err(invalid)?);
            }
            Some("display_name") => name = Some(field.text().await.map_err(invalid)?),
            Some("visibility") => {
                let value = field.text().await.map_err(invalid)?;
                meta.visibility = serde_json::from_value(Value::String(value)).map_err(|_| {
                    api_error(
                        StatusCode::BAD_REQUEST,
                        "visibility 必须是 public 或 unlisted",
                    )
                })?;
            }
            Some("tags") => {
                let text = field.text().await.map_err(invalid)?;
                if text.trim_start().starts_with('[') {
                    meta.tags.extend(
                        serde_json::from_str::<Vec<String>>(&text)
                            .map_err(|_| api_error(StatusCode::BAD_REQUEST, "tags 格式无效"))?,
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
        .ok_or_else(|| api_error(StatusCode::BAD_REQUEST, "未找到文件字段 file"))?;
    receive(&state, meta.clean()?, bytes).await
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

fn check_size(config: &crate::config::AppConfig, kind: Kind, size: u64) -> ApiResult<()> {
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

// A public digest-only lookup would reveal whether an unlisted file exists.
// A previous upload receipt lets its holder reuse the bytes without sending them.
pub async fn instant(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Instant>,
) -> ApiResult<Json<Value>> {
    let source = state.media(&body.source_id)?;
    verify(
        &headers,
        "x-management-token",
        source.management_token_hash.as_deref(),
    )?;
    if !source.approved() || format::kind_for(&source.blob.content_type) != Some(source.blob.kind) {
        return Err(missing());
    }
    check_size(&state.config, source.blob.kind, source.blob.size as u64)?;
    publish(&state, body.meta.clean()?, source.blob, None).await
}

async fn review(state: &AppState, item: &Media) -> anyhow::Result<ModerationStatus> {
    let b = &item.blob;
    moderation::notify(
        state.config.clone(),
        ModerationPayload {
            event: "upload",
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
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret)
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "无法签发管理令牌"))?;
    let token = URL_SAFE_NO_PAD.encode(secret);
    let _guard = state.catalog.writes.lock(blob.key.clone()).await;
    let existing = state.catalog.blob(&blob.sha256).map_err(catalog_failure)?;
    let fresh = existing.is_none();
    let audio = bytes.as_ref().filter(|_| blob.kind == Kind::Audio).cloned();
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
    let mut item = Media::new(blob, meta);
    item.management_token_hash = Some(digest(token.as_bytes()));
    let deferred = moderation::configured(&state.config) && !state.config.moderation_sync;
    let result = async {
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
        item.moderation_status = status.as_str().into();
        state.storage.save_manifest(&item).await?;
        if let Err(e) = state.catalog.insert(&item) {
            let _ = state.storage.delete(&item.manifest_key()).await;
            return Err(catalog_failure(e));
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        if fresh {
            let _ = state.storage.delete(&item.blob.key).await;
        }
        return Err(e);
    }
    let thumbnail = match audio {
        Some(source) => state.transcode.audio_thumbnail(&item.blob, source).await,
        None if fresh => state.transcode.enqueue_thumbnail(&item.blob),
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
                    current.moderation_status = status.as_str().into();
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
