use super::{verify, AppState};
use crate::{
    error::{api_error, catalog_failure, ApiResult},
    purge::Change,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

fn require_admin(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    verify(
        headers,
        "x-admin-token",
        state.config.admin_token_hash.as_deref(),
    )
}

pub async fn takedown(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    require_admin(&state, &headers)?;
    let _guard = state.catalog.writes.lock(state.media(&id)?.blob.key).await;
    let item = state.media(&id)?;
    state.storage.delete(&item.manifest_key()).await?;
    let last = match state.catalog.remove(&item) {
        Ok(last) => last,
        Err(e) => {
            let _ = state.storage.save_manifest(&item).await;
            return Err(catalog_failure(e));
        }
    };
    state.invalidate(&item, Change::Delete);
    if last && !state.reclaim(&item.blob.key).await {
        return Ok(StatusCode::ACCEPTED);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct StatsQuery {
    id: Option<String>,
}

pub async fn stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<StatsQuery>,
) -> ApiResult<Json<Value>> {
    require_admin(&state, &headers)?;
    let stats = state
        .stats
        .as_ref()
        .ok_or_else(|| api_error(StatusCode::NOT_IMPLEMENTED, "访问统计未启用"))?;
    let counts = stats.read(query.id.clone()).await.map_err(|error| {
        tracing::warn!(%error, "access statistics read failed");
        api_error(StatusCode::SERVICE_UNAVAILABLE, "访问统计暂不可用")
    })?;
    Ok(Json(
        json!({"id":query.id,"direct":counts.direct,"variant":counts.variant,"total":counts.direct+counts.variant}),
    ))
}
