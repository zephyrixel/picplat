use super::{media, verify, AppState};
use crate::{
    error::{api_error, bad_request, catalog_failure, ApiResult},
    model::ModerationStatus,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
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

pub async fn takedown_comment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    require_admin(&state, &headers)?;
    state
        .catalog
        .delete_comment(&id, None)
        .map_err(super::community::failure)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn takedown(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    require_admin(&state, &headers)?;
    state.remove(&id, |_| Ok(())).await
}

#[derive(Deserialize, Default)]
pub struct MediaQuery {
    status: Option<ModerationStatus>,
    limit: Option<usize>,
}

pub async fn media_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<MediaQuery>,
) -> ApiResult<Json<Value>> {
    require_admin(&state, &headers)?;
    let status = query.status.unwrap_or(ModerationStatus::Pending);
    let limit = query.limit.unwrap_or(50).clamp(1, 100);
    let catalog = state.catalog.clone();
    let rows = tokio::task::spawn_blocking(move || catalog.moderation_queue(status, limit))
        .await
        .map_err(catalog_failure)?
        .map_err(catalog_failure)?;
    let items = rows
        .iter()
        .map(|item| {
            let mut value = media::view(&state, item);
            value["admin_content_url"] = json!(format!("/api/admin/media/{}/content", item.id));
            value
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({"status": status, "items": items})))
}

pub async fn content(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    require_admin(&state, &headers)?;
    let item = state.media(&id)?;
    state.storage.ensure_configured("S3 未配置，媒体暂不可用")?;
    let mut response = state
        .storage
        .deliver(&item.blob.key, &item.blob.content_type, None)
        .await?;
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    Ok(response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    moderation_status: ModerationStatus,
}

pub async fn review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Review>,
) -> ApiResult<Json<Value>> {
    require_admin(&state, &headers)?;
    if body.moderation_status == ModerationStatus::Pending {
        return Err(bad_request("人工裁决必须是 approved 或 rejected"));
    }
    let item = state
        .edit(&id, |item| {
            item.moderation_status = body.moderation_status;
            Ok(())
        })
        .await?;
    Ok(Json(media::view(&state, &item)))
}

pub async fn reports(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<Value>> {
    require_admin(&state, &headers)?;
    let limit = query.limit.unwrap_or(100).clamp(1, 100);
    let catalog = state.catalog.clone();
    let rows = tokio::task::spawn_blocking(move || catalog.reports(limit))
        .await
        .map_err(catalog_failure)?
        .map_err(catalog_failure)?;
    Ok(Json(json!({"items": rows})))
}

#[derive(Deserialize, Default)]
pub struct LimitQuery {
    limit: Option<usize>,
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
