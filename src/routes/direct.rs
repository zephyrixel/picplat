//! A ticket authorizes just the checksummed objects described at prepare time.
//! The browser never chooses S3 keys, multipart IDs, or published metadata.
use super::{issue_token, upload, AppState};
use crate::{
    catalog::CatalogStore,
    error::{api_error, bad_request, catalog_failure, missing, ApiResult},
    format, keys,
    model::{digest, Blob, DirectSession, Kind, Metadata},
    storage::{s3_error, SignedPut, Storage, TTL},
};
use axum::{extract::State, http::StatusCode, Json};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct Prepare {
    #[serde(flatten)]
    meta: Metadata,
    sha256: String,
    size: u64,
    content_type: String,
    #[serde(default)]
    parts: Vec<String>,
    preview: Option<Preview>,
    duration: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
    upload_id: Option<String>,
}

#[derive(Deserialize)]
struct Preview {
    sha256: String,
    size: u64,
}

#[derive(Deserialize)]
pub struct Finalize {
    upload_id: String,
}

fn hash_bytes(hash: &str) -> ApiResult<[u8; 32]> {
    let invalid = || bad_request("SHA-256 必须为 64 位小写十六进制");
    if hash.bytes().any(|c| c.is_ascii_uppercase()) {
        return Err(invalid());
    }
    let mut bytes = [0; 32];
    hex::decode_to_slice(hash, &mut bytes).map_err(|_| invalid())?;
    Ok(bytes)
}

fn unsupported() -> crate::error::ApiError {
    api_error(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "不支持或与声明不符的媒体",
    )
}

fn enabled(state: &AppState) -> ApiResult<()> {
    if !state.config.direct_upload {
        return Err(missing());
    }
    state.storage.ensure_configured("S3 未配置")
}

impl Prepare {
    fn session(self, config: &crate::config::AppConfig) -> ApiResult<DirectSession> {
        let kind = format::kind_for(&self.content_type).ok_or_else(unsupported)?;
        upload::check_size(config, kind, self.size)?;
        if self.size == 0 || self.size > i64::MAX as u64 {
            return Err(bad_request("无效大小"));
        }
        let chunk_size = config.multipart_chunk_bytes as u64;
        let count = self.size.div_ceil(chunk_size);
        let multipart = self.size >= config.multipart_threshold_bytes && count > 1;
        if count > 10_000 || self.parts.len() as u64 != if multipart { count } else { 0 } {
            return Err(bad_request("分片数与文件大小不符"));
        }
        let (preview_hash, preview_size) = match self.preview {
            Some(p) if (1..=2 * 1024 * 1024).contains(&p.size) => {
                hash_bytes(&p.sha256)?;
                (Some(p.sha256), p.size)
            }
            Some(_) => return Err(bad_request("预览图超过大小限制")),
            None => (None, 0),
        };
        hash_bytes(&self.sha256)?;
        // S3 only supports COMPOSITE SHA-256 on multipart. Use its verifiable
        // checksum as the address, never a client assertion of the full hash.
        let (hash, checksums) = if multipart {
            let hashes = self
                .parts
                .iter()
                .map(|h| hash_bytes(h))
                .collect::<ApiResult<Vec<_>>>()?;
            (
                digest(hashes.as_flattened()),
                hashes.iter().map(|h| STANDARD.encode(h)).collect(),
            )
        } else {
            (self.sha256, Vec::new())
        };
        let (width, height) = self
            .width
            .zip(self.height)
            .filter(|&(w, h)| {
                kind == Kind::Video && (1..=16384).contains(&w) && (1..=16384).contains(&h)
            })
            .unzip();
        Ok(DirectSession {
            blob: Blob {
                key: keys::direct_key(&hash),
                sha256: hash,
                preview_hash,
                size: self.size as i64,
                content_type: self.content_type,
                kind,
                width,
                height,
                duration: self
                    .duration
                    .filter(|d| kind != Kind::Image && d.is_finite() && *d >= 0.0),
            },
            preview_size,
            chunk_size,
            checksums,
            remote_id: None,
            meta: self.meta.clean().map_err(bad_request)?,
        })
    }
}

fn expires() -> i64 {
    Utc::now().timestamp() + TTL as i64 + 5
}

fn existing(state: &AppState, expected: &Blob) -> ApiResult<Option<Blob>> {
    let existing = state
        .catalog
        .blob(&expected.sha256)
        .map_err(catalog_failure)?;
    if let Some(blob) = &existing {
        if blob.size != expected.size
            || blob.content_type != expected.content_type
            || !state
                .catalog
                .approved_blob(&blob.sha256)
                .map_err(catalog_failure)?
        {
            return Err(unsupported());
        }
    }
    Ok(existing)
}

pub async fn prepare(
    State(state): State<AppState>,
    Json(body): Json<Prepare>,
) -> ApiResult<Json<Value>> {
    enabled(&state)?;
    let resume = body.upload_id.clone();
    let whole = body.sha256.clone();
    let mut session = body.session(&state.config)?;
    // A previous single PUT (or a legacy upload) can already have a verified
    // whole-object digest, even if today's policy requests multipart.
    if !session.checksums.is_empty() {
        let _guard = state.catalog.lock_write(keys::direct_key(&whole)).await;
        let mut expected = session.blob.clone();
        expected.sha256 = whole;
        if let Some(stored) = existing(&state, &expected)? {
            let receipt = upload::commit(&state, session.meta, stored, false, None).await?;
            return Ok(Json(json!({"receipt":receipt.0})));
        }
    }
    let blob = &session.blob;
    let _guard = state.catalog.lock_write(blob.key.clone()).await;
    if let Some(stored) = existing(&state, blob)? {
        let receipt = upload::commit(&state, session.meta, stored, false, None).await?;
        return Ok(Json(json!({"receipt":receipt.0})));
    }
    if let Some(id) = resume {
        if let Some(previous) = state.catalog.direct(&id).map_err(catalog_failure)? {
            if previous.blob.sha256 == blob.sha256
                && previous.blob.preview_hash == blob.preview_hash
                && previous.preview_size == session.preview_size
                && previous.blob.size == blob.size
                && previous.blob.content_type == blob.content_type
                && previous.chunk_size == session.chunk_size
                && previous.checksums == session.checksums
            {
                session.remote_id = previous.remote_id;
                return sign(&state, &id, &session, true).await;
            }
        }
    }
    let id = issue_token()?;
    if !state
        .catalog
        .reserve_direct(&id, &session, state.config.direct_quota_bytes, expires())
        .map_err(catalog_failure)?
    {
        return Err(api_error(StatusCode::TOO_MANY_REQUESTS, "直传预留额度不足"));
    }
    let result = async {
        if !session.checksums.is_empty() {
            session.remote_id = Some(
                state
                    .storage
                    .start_direct_parts(&session.blob.key, &session.blob.content_type)
                    .await?,
            );
        }
        sign(&state, &id, &session, false).await
    }
    .await;
    if result.is_err() {
        if let Some(remote) = &session.remote_id {
            let _ = state
                .storage
                .abort_multipart_upload(&session.blob.key, remote)
                .await;
        }
        state.catalog.forget_direct(&id).map_err(catalog_failure)?;
    }
    result
}

async fn sign(
    state: &AppState,
    id: &str,
    session: &DirectSession,
    resume: bool,
) -> ApiResult<Json<Value>> {
    let storage = &state.storage;
    let b = &session.blob;
    let size = b.size as u64;
    let mut puts: Vec<Option<SignedPut>> = Vec::new();
    if let Some(remote) = &session.remote_id {
        let mut completed = std::collections::HashMap::new();
        if resume {
            for part in storage.list_multipart_parts(&b.key, remote).await? {
                completed.insert(part.part_number, part.size);
            }
        }
        for (i, checksum) in session.checksums.iter().enumerate() {
            let len = (size - i as u64 * session.chunk_size).min(session.chunk_size);
            let put = if completed.get(&((i + 1) as i32)) == Some(&(len as i64)) {
                None
            } else {
                Some(
                    storage
                        .sign_put(
                            &b.key,
                            len,
                            &b.content_type,
                            checksum,
                            Some((remote, i + 1)),
                        )
                        .await?,
                )
            };
            puts.push(put);
        }
    } else {
        puts.push(Some(
            storage
                .sign_put(
                    &b.key,
                    size,
                    &b.content_type,
                    &STANDARD.encode(hash_bytes(&b.sha256)?),
                    None,
                )
                .await?,
        ));
    }
    let preview = match &b.preview_hash {
        Some(hash) => Some(
            storage
                .sign_put(
                    &b.thumbnail_key(),
                    session.preview_size,
                    "image/webp",
                    &STANDARD.encode(hash_bytes(hash)?),
                    None,
                )
                .await?,
        ),
        None => None,
    };
    state
        .catalog
        .update_direct(id, session, expires())
        .map_err(catalog_failure)?;
    Ok(Json(
        json!({"upload_id":id,"puts":puts,"chunk_size":session.chunk_size,"preview":preview}),
    ))
}

pub async fn finalize(
    State(state): State<AppState>,
    Json(body): Json<Finalize>,
) -> ApiResult<Json<Value>> {
    enabled(&state)?;
    let id = &body.upload_id;
    let load = || {
        state
            .catalog
            .direct(id)
            .map_err(catalog_failure)?
            .ok_or_else(missing)
    };
    let _guard = state.catalog.lock_write(load()?.blob.key).await;
    let mut session = load()?;
    let result = async {
        let blob = if let Some(stored) = existing(&state, &session.blob)? {
            stored
        } else {
            verify(&state, &mut session).await?;
            session.blob.clone()
        };
        upload::commit(&state, session.meta.clone(), blob, false, None).await
    }
    .await;
    // Once consumed, only the keys and any outstanding multipart ID are
    // useful to the sweeper. Do not retain the part list or display metadata.
    session.checksums.clear();
    session.meta = Metadata::default();
    state
        .catalog
        .close_direct(id, &session)
        .map_err(catalog_failure)?;
    if result.is_err() {
        if let Err(error) = discard(&state.catalog, &state.storage, id, &session).await {
            tracing::warn!(%error, "direct upload cleanup deferred");
        }
    }
    result
}

async fn verify(state: &AppState, session: &mut DirectSession) -> ApiResult<()> {
    let storage = &state.storage;
    let b = &mut session.blob;
    let size = b.size as u64;
    let mut checksum = STANDARD.encode(hash_bytes(&b.sha256)?);
    if let Some(remote) = &session.remote_id {
        let parts = storage.list_multipart_parts(&b.key, remote).await?;
        if parts.len() != session.checksums.len()
            || parts.iter().enumerate().any(|(i, p)| {
                p.part_number != (i + 1) as i32
                    || p.size as u64
                        != (size - i as u64 * session.chunk_size).min(session.chunk_size)
            })
        {
            return Err(bad_request("分片不完整"));
        }
        storage
            .complete_multipart_upload(&b.key, remote, &parts, &session.checksums)
            .await?;
        checksum.push_str(&format!("-{}", parts.len()));
        session.remote_id = None;
    }
    if !storage
        .head_matches(&b.key, size, &b.content_type, &checksum)
        .await?
    {
        return Err(bad_request("对象大小、类型或校验值不匹配"));
    }
    let bytes = storage.prefix(&b.key, size, &b.content_type).await?;
    // The SVG validator needs the entire XML document, never just a valid
    // document followed by unchecked markup beyond the read window.
    if b.content_type == format::SVG && bytes.len() as u64 != size {
        return Err(unsupported());
    }
    let detected = format::sniff(&bytes).ok_or_else(unsupported)?;
    if detected.mime != b.content_type {
        return Err(unsupported());
    }
    if b.kind == Kind::Image && b.content_type != format::SVG {
        let (width, height) = dimensions(&bytes, 16384)?;
        b.width = Some(width);
        b.height = Some(height);
    }
    if let Some(hash) = &b.preview_hash {
        let key = b.thumbnail_key();
        if !storage
            .head_matches(
                &key,
                session.preview_size,
                "image/webp",
                &STANDARD.encode(hash_bytes(hash)?),
            )
            .await?
        {
            return Err(bad_request("预览图校验失败"));
        }
        let bytes = storage
            .prefix(&key, session.preview_size, "image/webp")
            .await?;
        if !format::sniff(&bytes).is_some_and(|f| f.mime == "image/webp") {
            return Err(unsupported());
        }
        dimensions(&bytes, state.config.thumbnail_max_dimension)?;
    }
    Ok(())
}

fn dimensions(bytes: &[u8], max: u32) -> ApiResult<(u32, u32)> {
    let size = imagesize::blob_size(bytes).map_err(|_| unsupported())?;
    if !(1..=max as usize).contains(&size.width) || !(1..=max as usize).contains(&size.height) {
        return Err(unsupported());
    }
    Ok((size.width as u32, size.height as u32))
}

async fn discard(
    catalog: &CatalogStore,
    storage: &Storage,
    id: &str,
    session: &DirectSession,
) -> anyhow::Result<bool> {
    let b = &session.blob;
    if let Some(remote) = &session.remote_id {
        storage
            .abort_multipart_upload(&b.key, remote)
            .await
            .map_err(s3_error)?;
    }
    if catalog.other_direct(&b.sha256, id)? {
        return Ok(false);
    }
    let live = catalog.source(&b.key)?;
    if b.preview_hash.is_some()
        && live.as_ref().and_then(|item| item.preview_hash.as_ref()) != b.preview_hash.as_ref()
    {
        storage.delete(&b.thumbnail_key()).await.map_err(s3_error)?;
    }
    if live.is_none() {
        storage.delete(&b.key).await.map_err(s3_error)?;
    }
    Ok(true)
}

pub(crate) async fn cleanup(catalog: &CatalogStore, storage: &Storage) -> anyhow::Result<()> {
    if !storage.configured() {
        return Ok(());
    }
    let mut after = String::new();
    loop {
        let batch = catalog.expired_direct(&after)?;
        if batch.is_empty() {
            return Ok(());
        }
        for (id, session) in batch {
            let _guard = catalog.lock_write(session.blob.key.clone()).await;
            // A resume can renew the ticket between listing this batch and
            // acquiring the lock. Don't abort an upload that is active again.
            if catalog.direct(&id)?.is_some() {
                after = id;
                continue;
            }
            match discard(catalog, storage, &id, &session).await {
                Ok(true) => catalog.forget_direct(&id)?,
                Ok(false) => (),
                Err(error) => tracing::warn!(%error,"failed to remove abandoned direct upload"),
            }
            after = id;
        }
    }
}
