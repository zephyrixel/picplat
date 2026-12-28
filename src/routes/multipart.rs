use super::{upload, AppState};
use crate::{
    catalog::CatalogStore,
    error::{api_error, catalog_failure, ApiResult},
    model::{digest, Metadata, MultipartSession},
    storage::{MultipartPart, Storage},
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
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
    mut requested: Vec<MultipartPartRequest>,
    expected_size: i64,
) -> ApiResult<Vec<MultipartPart>> {
    requested.sort_by_key(|part| part.part_number);
    parts.sort_by_key(|part| part.part_number);
    if !requested.is_empty()
        && (parts.len() != requested.len()
            || parts.iter().zip(requested).any(|(actual, part)| {
                part.part_number != actual.part_number || part.etag != actual.etag
            }))
    {
        return Err(api_error(StatusCode::BAD_REQUEST, "分片校验值不匹配"));
    }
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

#[derive(Deserialize)]
pub struct Initiate {
    #[serde(flatten)]
    meta: Metadata,
    size: u64,
    sha256: Option<String>,
}

pub async fn initiate(
    State(state): State<AppState>,
    Json(body): Json<Initiate>,
) -> ApiResult<Json<Value>> {
    let meta = body.meta.clean()?;
    let chunk_size = state.config.multipart_chunk_bytes;
    if body.size == 0
        || body.size > state.config.largest_upload()
        || body.size.div_ceil(chunk_size as u64) > 10000
    {
        return Err(api_error(StatusCode::PAYLOAD_TOO_LARGE, "文件大小超过限制"));
    }
    if body.size < state.config.multipart_threshold_bytes {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "文件未达到分片上传阈值，请使用普通上传接口",
        ));
    }
    let id = Uuid::new_v4().to_string();
    let key = format!("_staging/{id}");
    let remote_id = state.storage.create_multipart_upload(&key).await?;
    let session = MultipartSession {
        key,
        remote_id,
        meta,
        size: body.size,
        chunk_size,
        sha256: body.sha256,
    };
    if let Err(e) = state.catalog.add_session(&id, &session) {
        let _ = state
            .storage
            .abort_multipart_upload(&session.key, &session.remote_id)
            .await;
        return Err(catalog_failure(e));
    }
    Ok(Json(json!({"upload_id":id,"chunk_size":chunk_size})))
}

fn session(state: &AppState, id: &str) -> ApiResult<MultipartSession> {
    state
        .catalog
        .session(id)
        .map_err(catalog_failure)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期"))
}

pub async fn status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let s = session(&state, &id)?;
    let parts = state
        .storage
        .list_multipart_parts(&s.key, &s.remote_id)
        .await?;
    Ok(Json(
        json!({"upload_id":id,"chunk_size":s.chunk_size,"parts":parts}),
    ))
}

pub async fn part(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, i32)>,
    bytes: Bytes,
) -> ApiResult<Json<MultipartPart>> {
    let s = session(&state, &id)?;
    let chunk = s.chunk_size as u64;
    if number < 1
        || number as u64 > s.size.div_ceil(chunk)
        || bytes.len() as u64 != chunk.min(s.size - (number as u64 - 1) * chunk)
    {
        return Err(api_error(StatusCode::BAD_REQUEST, "分片大小或编号不正确"));
    }
    Ok(Json(
        state
            .storage
            .upload_multipart_part(&s.key, &s.remote_id, number, bytes)
            .await?,
    ))
}

pub async fn abort(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let _guard = state.catalog.writes.lock(id.clone()).await;
    let s = session(&state, &id)?;
    state
        .storage
        .abort_multipart_upload(&s.key, &s.remote_id)
        .await?;
    state.catalog.end_session(&id).map_err(catalog_failure)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn complete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MultipartCompleteRequest>,
) -> ApiResult<Json<Value>> {
    let _guard = state.catalog.writes.lock(id.clone()).await;
    let s = session(&state, &id)?;
    let parts = state
        .storage
        .list_multipart_parts(&s.key, &s.remote_id)
        .await?;
    let parts = select_multipart_parts(parts, body.parts, s.size as i64)?;
    state
        .storage
        .complete_multipart_upload(&s.key, &s.remote_id, &parts)
        .await?;
    let result = state.storage.get_object(&s.key).await;
    if state.storage.delete(&s.key).await.is_ok() {
        state.catalog.end_session(&id).map_err(catalog_failure)?;
    } else {
        tracing::warn!("temporary object cleanup deferred until session expiry");
    }
    let bytes = result?;
    if bytes.len() as u64 != s.size
        || s.sha256
            .is_some_and(|hash| !hash.eq_ignore_ascii_case(&digest(&bytes)))
    {
        return Err(api_error(StatusCode::BAD_REQUEST, "分片合并文件校验失败"));
    }
    upload::receive(&state, s.meta, bytes).await
}

pub(crate) async fn cleanup(catalog: &CatalogStore, storage: &Storage) -> anyhow::Result<()> {
    if !storage.config.storage_configured() {
        return Ok(());
    }
    let mut after = (String::new(), String::new());
    loop {
        let batch = catalog.expired_sessions((&after.0, &after.1))?;
        if batch.is_empty() {
            return Ok(());
        }
        for (created, id, data) in batch {
            after = (created, id.clone());
            let _guard = catalog.writes.lock(id.clone()).await;
            let Ok(session) = serde_json::from_str::<MultipartSession>(&data) else {
                tracing::warn!("invalid expired multipart session");
                continue;
            };
            // Completion can leave a staged object if the process stops after
            // the S3 merge. Both operations are idempotent on retry.
            if session.key == format!("_staging/{id}")
                && storage
                    .abort_multipart_upload(&session.key, &session.remote_id)
                    .await
                    .is_ok()
                && storage.delete(&session.key).await.is_ok()
            {
                catalog.end_session(&id)?;
            } else {
                tracing::warn!("multipart cleanup deferred until next sweep");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let repeated = (0..2)
            .map(|_| MultipartPartRequest {
                part_number: 1,
                etag: "a".into(),
            })
            .collect();
        assert!(select_multipart_parts(parts.clone(), repeated, 8).is_err());
        let selected = select_multipart_parts(parts, vec![], 8).expect("parts should merge");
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
            vec![],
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
            vec![],
            8,
        )
        .is_err());
    }
}
