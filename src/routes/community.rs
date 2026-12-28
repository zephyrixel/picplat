use super::{issue_token, media, AppState};
use crate::{
    catalog::{
        Collection, CollectionEdit, CommentInput, CommentQuery, CommunityError, Search, Target,
    },
    error::{api_error, bad_request, catalog_failure, ApiError, ApiResult},
    model::Media,
    rate,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode},
    middleware,
    routing::{delete, get, post, put},
    Extension, Json, Router,
};
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    let comments = rate::Limit::per_minute(12);
    let likes = rate::Limit::per_minute(60);
    let discussion = Router::new()
        .route(
            "/comments",
            get(list_comments)
                .merge(post(comment).layer(middleware::from_fn_with_state(comments, rate::check))),
        )
        .route(
            "/like",
            put(set_like)
                .delete(set_like)
                .layer(middleware::from_fn_with_state(likes, rate::check)),
        );
    Router::new()
        .nest(
            "/media/:id",
            discussion.clone().layer(Extension(Target::Media)),
        )
        .nest(
            "/collections/:id",
            discussion.layer(Extension(Target::Collections)),
        )
        .route("/collections", get(list).post(create))
        .route("/collections/:id", get(detail).patch(edit).delete(remove))
        .route("/comments/:id", delete(remove_comment))
        .route("/comments/:id/report", post(report_comment))
}

pub(super) fn failure(error: anyhow::Error) -> ApiError {
    use CommunityError::*;
    match error.downcast_ref::<CommunityError>() {
        Some(Invalid(_)) => bad_request(error.to_string()),
        Some(Missing) => api_error(StatusCode::NOT_FOUND, error.to_string()),
        Some(Forbidden) => api_error(StatusCode::FORBIDDEN, error.to_string()),
        Some(ConfirmExposure) => api_error(StatusCode::CONFLICT, error.to_string()),
        None => catalog_failure(error),
    }
}

fn management(headers: &HeaderMap) -> ApiResult<&str> {
    headers
        .get("x-management-token")
        .and_then(|s| s.to_str().ok())
        .ok_or_else(|| api_error(StatusCode::FORBIDDEN, "需要管理令牌"))
}

fn visitor(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-visitor-token")
        .and_then(|s| s.to_str().ok())
        .filter(|s| (16..=128).contains(&s.len()) && !s.trim().is_empty())
}

fn view(state: &AppState, (collection, items): (Collection, Vec<Media>)) -> Value {
    let mut value = json!(collection);
    value["items"] = json!(media::views(state, &items));
    value
}

async fn list(
    State(state): State<AppState>,
    Query(search): Query<Search>,
) -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let (items, next) = state
            .catalog
            .list_collections(search)
            .map_err(media::search_error)?;
        Ok(Json(
            json!({"items":items,"next_cursor":next,"has_more":next.is_some()}),
        ))
    })
    .await
    .map_err(catalog_failure)?
}

async fn detail(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let collection = state.catalog.collection(&id).map_err(failure)?;
    Ok(Json(view(&state, collection)))
}

async fn create(
    State(state): State<AppState>,
    Json(body): Json<CollectionEdit>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let token = issue_token()?;
    let collection = state
        .catalog
        .save_collection(None, &token, body)
        .map_err(failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"collection":view(&state,collection),"management_token":token})),
    ))
}

async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<CollectionEdit>,
) -> ApiResult<Json<Value>> {
    let collection = state
        .catalog
        .save_collection(Some(&id), management(&headers)?, body)
        .map_err(failure)?;
    Ok(Json(view(&state, collection)))
}

async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    state
        .catalog
        .delete_collection(&id, management(&headers)?)
        .map_err(failure)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_like(
    State(state): State<AppState>,
    Extension(target): Extension<Target>,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let visitor = visitor(&headers).ok_or_else(|| bad_request("需要访客令牌"))?;
    let liked = method == Method::PUT;
    let counts = state
        .catalog
        .set_like(target, &id, visitor, liked)
        .map_err(failure)?;
    Ok(Json(
        json!({"liked":liked,"like_count":counts.like_count,"comment_count":counts.comment_count}),
    ))
}

async fn list_comments(
    State(state): State<AppState>,
    Extension(target): Extension<Target>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<CommentQuery>,
) -> ApiResult<Json<Value>> {
    let discussion = state
        .catalog
        .discussion(target, &id, visitor(&headers), query)
        .map_err(failure)?;
    Ok(Json(json!(discussion)))
}

async fn comment(
    State(state): State<AppState>,
    Extension(target): Extension<Target>,
    Path(id): Path<String>,
    Json(body): Json<CommentInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let token = issue_token()?;
    let id = state
        .catalog
        .add_comment(target, &id, body, &token)
        .map_err(failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"id":id,"management_token":token})),
    ))
}

async fn remove_comment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    state
        .catalog
        .delete_comment(&id, Some(management(&headers)?))
        .map_err(failure)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn report_comment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<media::Report>,
) -> ApiResult<StatusCode> {
    state
        .catalog
        .report_comment(&id, body.reason()?)
        .map_err(failure)?;
    Ok(StatusCode::CREATED)
}
