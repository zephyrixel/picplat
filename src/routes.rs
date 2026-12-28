pub mod admin;
pub mod delivery;
pub mod media;
pub mod multipart;
pub mod upload;
mod variant;

use crate::{
    catalog::CatalogStore,
    config::AppConfig,
    error::{api_error, catalog_failure, missing, ApiResult},
    metrics::AppMetrics,
    model::{digest, Media},
    moderation,
    purge::{Change, PurgeQueue},
    stats::AccessStats,
    storage::Storage,
    transcode::TranscodeQueue,
};
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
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
        let _guard = self.catalog.writes.lock(self.media(id)?.blob.key).await;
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
        if self.storage.remove_blob(key).await.is_err()
            || self.transcode.forget(key).is_err()
            || self.catalog.forget_blob(key).is_err()
        {
            tracing::warn!(key, "blob cleanup deferred until next start");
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
    ) -> ApiResult<axum::http::StatusCode> {
        let _guard = self.catalog.writes.lock(self.media(id)?.blob.key).await;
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
            return Ok(axum::http::StatusCode::ACCEPTED);
        }
        Ok(axum::http::StatusCode::NO_CONTENT)
    }

    fn invalidate(&self, item: &Media, event: Change) {
        if let Some(queue) = &self.purge {
            queue.invalidate(&self.storage, &item.id, event);
            if let Some(old) = &item.legacy_key {
                queue.invalidate(&self.storage, old, event);
            }
        }
    }
}

fn verify(headers: &HeaderMap, name: &str, expected_hash: Option<&str>) -> ApiResult<()> {
    if let (Some(token), Some(hash)) = (headers.get(name), expected_hash) {
        if bool::from(digest(token.as_bytes()).as_bytes().ct_eq(hash.as_bytes())) {
            return Ok(());
        }
    }
    Err(api_error(StatusCode::FORBIDDEN, "令牌无效"))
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
        "storage_ready": readiness,
        "max_upload_bytes": state.config.max_upload_bytes,
        "max_video_upload_bytes": state.config.max_video_upload_bytes,
        "max_audio_upload_bytes": state.config.max_audio_upload_bytes,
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
