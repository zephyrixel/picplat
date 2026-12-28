use super::{verify_management, AppState};
use crate::{
    catalog::{PreviewState, Search, SearchError, TranscodeStatus},
    error::{bad_request, catalog_failure, missing, ApiResult},
    model::{Media, Visibility},
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

pub(super) fn view(state: &AppState, item: &Media) -> Value {
    let job = if item.blob.can_thumbnail() {
        state
            .transcode
            .status_for(&item.blob.key)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "thumbnail status unavailable");
                None
            })
    } else {
        None
    };
    let preview_state = state
        .catalog
        .preview_state(&item.blob.key)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "preview state unavailable");
            PreviewState::Missing
        });
    view_with_job(state, item, job.as_ref(), preview_state)
}

fn view_with_job(
    state: &AppState,
    item: &Media,
    job: Option<&TranscodeStatus>,
    preview_state: PreviewState,
) -> Value {
    let policy = &state.config.links;
    let expires = policy
        .signing
        .as_ref()
        .map(|s| Utc::now().timestamp() + i64::from(s.ttl));
    let link = |path: String| match policy.signing.as_ref().zip(expires) {
        Some((signer, ttl)) => signer.sign(&path, ttl),
        None => path,
    };
    let id = &item.id;
    let direct = link(format!("/i/{id}"));
    let blob = &item.blob;
    let mut value = json!({
        "id": id,
        "display_name": item.meta.display_name,
        "visibility": item.meta.visibility,
        "created_at": item.created_at,
        "tags": item.meta.tags,
        "moderation_status": item.moderation_status,
        "size": blob.size,
        "like_count": item.counts.like_count,
        "comment_count": item.counts.comment_count,
        "content_type": blob.content_type,
        "kind": blob.kind,
        "duration": blob.duration,
        "width": blob.width,
        "height": blob.height,
    });
    // Pending and rejected media remain visible to their receipt holder for
    // status refresh, while sharing operations stay unavailable until approval.
    if item.approved() {
        value["url"] = json!(policy.public_url(&direct));
        value["download_url"] = json!(policy.public_url(&link(format!("/i/{id}?download=1"))));
        let image = blob.can_transform();
        if image {
            value["variant_url"] = json!(policy.public_url(&link(format!("/v/{id}"))));
        }
        if blob.can_thumbnail() && preview_state != PreviewState::Failed {
            if image
                || blob.preview_hash.is_some()
                || blob.key.starts_with(crate::keys::DIRECT_PREFIX)
                || job.is_some_and(TranscodeStatus::succeeded)
            {
                value["thumbnail_url"] = json!(link(format!("/i/{id}?thumbnail=1")));
            }
            if let Some(job) = job {
                value["transcode_status"] = json!(job);
            }
        }
        if policy.referers.is_some() {
            value["preview_url"] = json!(direct);
        }
        if let Some(expires) = expires {
            value["expires_at"] = json!(expires);
        }
    }
    value
}

pub(super) fn search_error(error: SearchError) -> crate::error::ApiError {
    match error {
        SearchError::InvalidCursor => bad_request("游标无效或筛选条件已改变"),
        SearchError::UnsupportedSort => bad_request("此列表不支持该排序"),
        SearchError::Storage(error) => catalog_failure(error),
    }
}

pub(super) fn views(state: &AppState, items: &[Media]) -> Vec<Value> {
    let keys: Vec<_> = items
        .iter()
        .filter(|item| item.blob.can_thumbnail())
        .map(|item| item.blob.key.as_str())
        .collect();
    let jobs = state.transcode.statuses_for(&keys).unwrap_or_else(|error| {
        tracing::warn!(%error, "thumbnail status unavailable");
        Default::default()
    });
    let states = state
        .catalog
        .preview_states_for(&keys)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "preview states unavailable");
            Default::default()
        });
    items
        .iter()
        .map(|item| {
            view_with_job(
                state,
                item,
                jobs.get(&item.blob.key),
                states.get(&item.blob.key).copied().unwrap_or_default(),
            )
        })
        .collect()
}

pub async fn list(
    State(state): State<AppState>,
    Query(search): Query<Search>,
) -> ApiResult<Json<Value>> {
    state.storage.ensure_configured("S3 未配置，图库暂不可用")?;
    // A short substring may still require a scan. Keep database waits and
    // response assembly off the async worker servicing other requests.
    tokio::task::spawn_blocking(move || {
        let (items, next) = state.catalog.list(search).map_err(search_error)?;
        for item in &items {
            state.ensure_thumbnail(&item.blob);
        }
        let items = views(&state, &items);
        Ok(Json(
            json!({"items":items,"next_cursor":next,"has_more":next.is_some()}),
        ))
    })
    .await
    .map_err(catalog_failure)?
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let item = state.media(&id)?;
    if !item.approved() {
        if !headers.contains_key("x-management-token") {
            return Err(missing());
        }
        verify_management(&headers, &item)?;
    }
    state.ensure_thumbnail(&item.blob);
    Ok(Json(view(&state, &item)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    display_name: Option<String>,
    visibility: Option<Visibility>,
    tags: Option<Vec<String>>,
}

pub async fn patch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Patch>,
) -> ApiResult<Json<Value>> {
    let item = state
        .edit(&id, |item| {
            verify_management(&headers, item)?;
            if let Some(v) = body.display_name {
                item.meta.display_name = v;
            }
            if let Some(v) = body.visibility {
                item.meta.visibility = v;
            }
            if let Some(v) = body.tags {
                item.meta.tags = v;
            }
            item.meta = std::mem::take(&mut item.meta)
                .clean()
                .map_err(bad_request)?;
            Ok(())
        })
        .await?;
    Ok(Json(view(&state, &item)))
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    state
        .remove(&id, |item| verify_management(&headers, item))
        .await
}

#[derive(Deserialize)]
pub struct Report {
    reason: String,
}

impl Report {
    pub(super) fn reason(&self) -> ApiResult<&str> {
        let reason = self.reason.trim();
        if reason.is_empty() || reason.chars().count() > 1000 {
            return Err(bad_request("举报理由应为 1 到 1000 个字符"));
        }
        Ok(reason)
    }
}

pub async fn report(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Report>,
) -> ApiResult<StatusCode> {
    let reason = body.reason()?;
    if !state.catalog.report(&id, reason).map_err(catalog_failure)? {
        return Err(missing());
    }
    Ok(StatusCode::CREATED)
}
