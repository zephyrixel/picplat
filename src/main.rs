mod auth;
mod catalog;
mod config;
mod error;
mod links;
mod metrics;
mod moderation;
mod purge;
mod routes;
mod stats;
mod storage;
mod transcode;

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{header, Request},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
    Router,
};
use config::AppConfig;
use routes::{
    access_stats, auth_login, auth_logout, auth_me, create_token, delete_images, direct_link,
    health, image_variant, list_images, list_tokens, metrics as metrics_endpoint, multipart_abort,
    multipart_complete, multipart_initiate, multipart_part, multipart_status, revoke_token,
    sign_link, upload, AppState,
};
use std::{path::PathBuf, sync::Arc};
use tokio::net::TcpListener;
use tower_http::{services::ServeDir, trace::TraceLayer};
use tracing::{info, Instrument};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .json()
        .init();
    let mut config = AppConfig::from_env()?;
    let (purge, purge_worker) = config
        .purge_hook
        .take()
        .map(purge::PurgeHook::start)
        .unzip();
    let config = Arc::new(config);
    let stats = config
        .stats_db_path
        .as_deref()
        .map(stats::AccessStats::open)
        .transpose()?
        .map(Arc::new);
    let catalog = Arc::new(catalog::CatalogStore::open(&config.catalog_db_path)?);
    let storage = storage::Storage::from_config(config.clone()).await;
    let transcode = Arc::new(transcode::TranscodeQueue::open(
        &config.transcode_queue_db_path,
        storage.clone(),
        config.clone(),
    )?);
    let transcode_worker = tokio::spawn(transcode.clone().run());
    let auth = auth::AuthStore::open(&config)?.map(Arc::new);
    let app_state = AppState {
        config: config.clone(),
        storage,
        metrics: Arc::new(metrics::AppMetrics::new()),
        auth,
        stats,
        catalog,
        purge,
        transcode: Some(transcode),
    };
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    info!(address = %addr, "picplat server listening");
    axum::serve(listener, router(app_state))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    if let Some(worker) = purge_worker {
        if tokio::time::timeout(std::time::Duration::from_secs(6), worker)
            .await
            .is_err()
        {
            tracing::warn!("CDN purge queue did not drain before shutdown");
        }
    }
    transcode_worker.abort();
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("install Ctrl-C handler");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
}

fn router(app_state: AppState) -> Router {
    let config = &app_state.config;
    let max_body =
        usize::try_from(config.max_upload_bytes.saturating_add(1024 * 1024)).unwrap_or(usize::MAX);
    Router::new()
        .route("/i/*key", get(direct_link))
        .route("/v/*key", get(image_variant))
        .route_layer(middleware::from_fn_with_state(
            app_state.clone(),
            image_access,
        ))
        .route("/api/health", get(health))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/tokens", get(list_tokens).post(create_token))
        .route("/api/auth/tokens/:id", delete(revoke_token))
        .route("/metrics", get(metrics_endpoint))
        .route("/api/upload", post(upload))
        .route("/api/upload/multipart", post(multipart_initiate))
        .route("/api/upload/multipart/:upload_id", get(multipart_status).delete(multipart_abort))
        .route("/api/upload/multipart/:upload_id/parts/:part_number", post(multipart_part))
        .route("/api/upload/multipart/:upload_id/complete", post(multipart_complete))
        .route("/api/images", get(list_images).delete(delete_images))
        .route("/api/images/metadata", axum::routing::patch(routes::organize_images))
        .route("/api/library", get(routes::library))
        .route("/api/albums", post(routes::create_album))
        .route("/api/albums/:id", delete(routes::delete_album))
        .route("/api/tags", post(routes::create_tag))
        .route("/api/tags/:id", delete(routes::delete_tag))
        .route("/api/images/sign", post(sign_link))
        .route("/api/stats", get(access_stats))
        .fallback_service(
            ServeDir::new(PathBuf::from("web/dist")).append_index_html_on_directories(true),
        )
        .layer(DefaultBodyLimit::max(max_body))
        .layer(middleware::from_fn(security_headers))
        .layer(middleware::from_fn_with_state(
            app_state.clone(),
            request_context,
        ))
        // The default trace span includes query strings and would log signed links.
        .layer(TraceLayer::new_for_http().make_span_with(|request: &Request<Body>| {
            tracing::debug_span!("request", method = %request.method(), path = %request.uri().path(), version = ?request.version())
        }))
        .with_state(app_state)
}

async fn image_access(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    use axum::response::IntoResponse;
    let policy = &state.config.links;
    if !policy.protected() {
        return next.run(request).await;
    }
    let mut response = match policy.authorize(
        request.uri(),
        request.headers(),
        chrono::Utc::now().timestamp(),
    ) {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    };
    no_store(&mut response);
    response
}

fn no_store(response: &mut Response) {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
}

async fn request_context(
    axum::extract::State(state): axum::extract::State<AppState>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let request_id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| (8..=128).contains(&value.len()))
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let method = request.method().to_string();
    let path = request.uri().path().to_owned();
    let started = std::time::Instant::now();
    request.extensions_mut().insert(request_id.clone());
    let span = tracing::info_span!("http_request", request_id = %request_id, method = %method, path = %path);
    let mut response = next.run(request).instrument(span).await;
    let status = response.status();
    if path == "/api/stats"
        || (state.config.links.signing.is_some()
            && matches!(
                path.as_str(),
                "/api/images" | "/api/upload" | "/api/images/sign"
            ))
    {
        no_store(&mut response);
    }
    let metrics_path = if path.starts_with("/i/") {
        "/i/*key"
    } else if path.starts_with("/v/") {
        "/v/*key"
    } else {
        path.as_str()
    };
    state
        .metrics
        .observe_request(&method, metrics_path, status.as_u16(), started);
    info!(request_id = %request_id, method = %method, path = %path, status = status.as_u16(), "HTTP request completed");
    if let Ok(value) = axum::http::HeaderValue::from_str(&request_id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

async fn security_headers(request: Request<Body>, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        header::HeaderName::from_static("permissions-policy"),
        axum::http::HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_static(
            "default-src 'self'; base-uri 'self'; frame-ancestors 'none'; object-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: http: https:; connect-src 'self'",
        ),
    );
    response
}

#[cfg(test)]
mod delivery_tests;
