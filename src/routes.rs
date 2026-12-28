pub mod admin;
pub mod community;
pub mod delivery;
pub mod direct;
pub mod media;
pub mod multipart;
pub mod upload;
mod variant;

use crate::{
    catalog::CatalogStore,
    config::AppConfig,
    error::{api_error, catalog_failure, missing, ApiResult},
    metrics::AppMetrics,
    model::{token_matches, Blob, Media},
    moderation,
    purge::{Change, PurgeQueue},
    stats::AccessStats,
    storage::{s3_error, Storage},
    transcode::TranscodeQueue,
};
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub storage: Storage,
    pub metrics: Arc<AppMetrics>,
    pub stats: Option<Arc<AccessStats>>,
    pub catalog: Arc<CatalogStore>,
    pub purge: Option<PurgeQueue>,
    pub transcode: Arc<TranscodeQueue>,
}

impl AppState {
    fn media(&self, id: &str) -> ApiResult<Media> {
        self.catalog
            .get(id)
            .map_err(catalog_failure)?
            .ok_or_else(missing)
    }

    // Re-read under the blob lock so a concurrent moderation result, metadata
    // edit or removal cannot be lost or resurrected in the S3 manifest.
    async fn edit(
        &self,
        id: &str,
        change: impl FnOnce(&mut Media) -> ApiResult<()>,
    ) -> ApiResult<Media> {
        let _guard = self.catalog.lock_write(self.media(id)?.blob.key).await;
        let previous = self.media(id)?;
        let mut item = previous.clone();
        change(&mut item)?;
        self.storage.save_manifest(&item).await?;
        if let Err(e) = self.catalog.update(&item) {
            let _ = self.storage.save_manifest(&previous).await;
            return Err(catalog_failure(e));
        }
        self.invalidate(&item, Change::Upsert);
        Ok(item)
    }

    // Called at startup or while holding the last reference's write lock.
    pub(crate) async fn reclaim(&self, key: &str) -> bool {
        let cleanup = self
            .storage
            .remove_blob(key)
            .await
            .map_err(s3_error)
            .and_then(|_| self.transcode.forget(key))
            .and_then(|_| self.catalog.forget_blob(key));
        if let Err(error) = cleanup {
            tracing::warn!(key, %error, "blob cleanup deferred until next start");
            return false;
        }
        true
    }

    // Remove one media record while holding its blob lock. The caller supplies
    // authorization so admin and receipt-token deletion share exactly the same
    // manifest, catalog, purge and last-reference cleanup path.
    pub(crate) async fn remove(
        &self,
        id: &str,
        authorize: impl FnOnce(&Media) -> ApiResult<()>,
    ) -> ApiResult<StatusCode> {
        let _guard = self.catalog.lock_write(self.media(id)?.blob.key).await;
        let item = self.media(id)?;
        authorize(&item)?;
        self.storage.delete(&item.manifest_key()).await?;
        let last = match self.catalog.remove(&item) {
            Ok(last) => last,
            Err(e) => {
                let _ = self.storage.save_manifest(&item).await;
                return Err(catalog_failure(e));
            }
        };
        self.invalidate(&item, Change::Delete);
        if last && !self.reclaim(&item.blob.key).await {
            return Ok(StatusCode::ACCEPTED);
        }
        Ok(StatusCode::NO_CONTENT)
    }

    fn invalidate(&self, item: &Media, event: Change) {
        if let Some(queue) = &self.purge {
            queue.invalidate(&self.config.links, &item.id, event);
            if let Some(old) = &item.legacy_key {
                queue.invalidate(&self.config.links, old, event);
            }
        }
    }

    /// Claim a missing preview without making the request wait for decoding.
    /// The catalog transition is idempotent, so gallery cards and direct image
    /// requests can race safely on the same Blob.
    pub(crate) fn ensure_thumbnail(&self, blob: &Blob) {
        if !blob.can_thumbnail() || blob.preview_hash.is_some() {
            return;
        }
        if let Err(error) = self.transcode.enqueue_thumbnail(blob) {
            tracing::warn!(key = %blob.key, %error, "could not enqueue lazy thumbnail");
        }
    }
}

fn issue_token() -> ApiResult<String> {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret)
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "无法签发管理令牌"))?;
    Ok(URL_SAFE_NO_PAD.encode(secret))
}

fn verify_management(headers: &HeaderMap, item: &Media) -> ApiResult<()> {
    verify(
        headers,
        "x-management-token",
        item.management_token_hash.as_deref(),
    )
}

fn verify(headers: &HeaderMap, name: &str, expected_hash: Option<&str>) -> ApiResult<()> {
    if let (Some(token), Some(hash)) = (headers.get(name), expected_hash) {
        if token_matches(token.as_bytes(), hash) {
            return Ok(());
        }
    }
    Err(api_error(StatusCode::FORBIDDEN, "令牌无效"))
}

pub async fn health(State(state): State<AppState>) -> Response {
    let configured = state.storage.configured();
    let readiness = if configured {
        timeout(Duration::from_secs(3), state.storage.readiness())
            .await
            .unwrap_or_else(|_| Err("S3 readiness check timed out".into()))
    } else {
        Err("S3 未配置".into())
    };
    let healthy = !configured || readiness.is_ok();
    let storage_ready = match readiness {
        Ok(()) => json!({ "ready": true }),
        Err(error) => json!({ "ready": false, "error": error }),
    };
    let status = if healthy {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = json!({
        "status": if healthy { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "storage_configured": configured,
        "direct_upload": configured && state.config.direct_upload,
        "storage_mode": if configured { "s3" } else { "unconfigured" },
        "storage_ready": storage_ready,
        "max_upload_bytes": state.config.max_upload_bytes,
        "max_video_upload_bytes": state.config.max_video_upload_bytes,
        "max_audio_upload_bytes": state.config.max_audio_upload_bytes,
        "thumbnail_max_dimension": state.config.thumbnail_max_dimension,
        "multipart_threshold_bytes": state.config.multipart_threshold_bytes,
        "multipart_chunk_bytes": state.config.multipart_chunk_bytes,
        "moderation_configured": moderation::configured(&state.config),
        "watermark_scope": state.config.watermark.scope,
    });
    (status, Json(body)).into_response()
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
