mod auth;
mod config;
mod error;
mod metrics;
mod routes;
mod storage;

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
    auth_login, auth_logout, auth_me, create_token, delete_images, direct_link, health,
    image_variant, list_images, list_tokens, metrics as metrics_endpoint, revoke_token, upload,
    AppState,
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
    let config = Arc::new(AppConfig::from_env());
    let storage = storage::Storage::from_config(config.clone()).await;
    let auth = auth::AuthStore::open(&config)?.map(Arc::new);
    let app_state = AppState {
        config: config.clone(),
        storage,
        metrics: Arc::new(metrics::AppMetrics::new()),
        auth,
    };
    let max_body =
        usize::try_from(config.max_upload_bytes.saturating_add(1024 * 1024)).unwrap_or(usize::MAX);
    let addr = format!("{}:{}", config.host, config.port);
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/tokens", get(list_tokens).post(create_token))
        .route("/api/auth/tokens/:id", delete(revoke_token))
        .route("/metrics", get(metrics_endpoint))
        .route("/api/upload", post(upload))
        .route("/api/images", get(list_images).delete(delete_images))
        .route("/i/*key", get(direct_link))
        .route("/v/*key", get(image_variant))
        .fallback_service(
            ServeDir::new(PathBuf::from("web/dist")).append_index_html_on_directories(true),
        )
        .layer(DefaultBodyLimit::max(max_body))
        .layer(middleware::from_fn(security_headers))
        .layer(middleware::from_fn_with_state(
            app_state.clone(),
            request_context,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(app_state);
    let listener = TcpListener::bind(&addr).await?;
    info!(address = %addr, "picplat server listening");
    axum::serve(listener, app).await?;
    Ok(())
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
    let metrics_path = if path.starts_with("/i/") {
        "/i/*key"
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
