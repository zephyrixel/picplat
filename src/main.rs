mod av;
mod catalog;
mod config;
mod error;
mod format;
mod keys;
mod links;
mod metrics;
mod model;
mod moderation;
mod purge;
mod rate;
mod recovery;
mod routes;
mod stats;
mod storage;
mod transcode;
mod watermark;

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
use routes::{admin, delivery, direct, media, multipart, upload, AppState};
use std::{path::PathBuf, sync::Arc};
use tokio::net::TcpListener;
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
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
    let catalog = Arc::new(catalog::CatalogStore::open(&config.catalog_db_path)?);
    let storage = storage::Storage::from_config(config.clone()).await?;
    let transcode = Arc::new(transcode::TranscodeQueue::new(
        catalog::JobStore::open(&config.transcode_queue_db_path)?,
        storage.clone(),
        catalog.clone(),
        config.clone(),
    ));
    recovery::run(&catalog, &storage, &transcode).await?;
    let stats = config
        .stats_db_path
        .as_deref()
        .filter(|_| config.admin_token_hash.is_some())
        .map(catalog::AccessStore::open)
        .transpose()?
        .map(|store| {
            Arc::new(stats::AccessStats::start(
                store,
                config.storage_configured().then(|| catalog.clone()),
            ))
        });
    let maintenance_worker = tokio::spawn(maintenance(catalog.clone(), storage.clone()));
    let app_state = AppState {
        config: config.clone(),
        storage,
        metrics: Arc::new(metrics::AppMetrics::new()),
        stats,
        catalog,
        purge,
        transcode,
    };
    if config.storage_configured() {
        for key in app_state.catalog.unused_blobs()? {
            app_state.reclaim(&key).await;
        }
    }
    let transcode_worker = tokio::spawn(app_state.transcode.clone().run());
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    info!(address = %addr, "picplat server listening");
    axum::serve(
        listener,
        router(app_state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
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
    maintenance_worker.abort();
    transcode_worker.abort();
    Ok(())
}

async fn maintenance(catalog: Arc<catalog::CatalogStore>, storage: storage::Storage) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if let Err(error) = multipart::cleanup(&catalog, &storage).await {
            tracing::warn!(%error, "multipart cleanup failed");
        }
        if let Err(error) = direct::cleanup(&catalog, &storage).await {
            tracing::warn!(%error, "direct upload cleanup failed");
        }
        let db = catalog.clone();
        match tokio::task::spawn_blocking(move || db.maintain()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "catalog maintenance failed"),
            Err(error) => tracing::error!(%error, "catalog maintenance stopped unexpectedly"),
        }
    }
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
    let upload_origin = config.upload_origin().unwrap_or_default();
    let policy = format!("default-src 'self'; base-uri 'self'; frame-ancestors 'none'; object-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: http: https:; connect-src 'self' {upload_origin}")
        .trim_end().parse::<axum::http::HeaderValue>().expect("valid CSP origin");
    let max_body =
        usize::try_from(config.largest_upload().saturating_add(1024 * 1024)).unwrap_or(usize::MAX);
    let mut api = routes::community::router()
        .route("/media", get(media::list))
        .route(
            "/media/:id",
            get(media::get).patch(media::patch).delete(media::delete),
        )
        .route("/media/:id/report", post(media::report));
    if config.admin_token_hash.is_some() {
        api = api
            .route("/admin/media", get(admin::media_queue))
            .route(
                "/admin/media/:id",
                delete(admin::takedown).patch(admin::review),
            )
            .route("/admin/media/:id/content", get(admin::content))
            .route("/admin/comments/:id", delete(admin::takedown_comment))
            .route("/admin/reports", get(admin::reports))
            .route("/admin/stats", get(admin::stats));
    }
    let uploads = Router::new()
        .route(
            "/upload/prepare",
            post(direct::prepare).layer(DefaultBodyLimit::max(768 * 1024)),
        )
        .route("/upload/finalize", post(direct::finalize))
        .route("/upload/instant", post(upload::instant))
        .route("/upload/multipart", post(multipart::initiate))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .route("/upload", post(upload::upload))
        .route(
            "/upload/multipart/:upload_id",
            get(multipart::status).delete(multipart::abort),
        )
        .route(
            "/upload/multipart/:upload_id/parts/:part_number",
            post(multipart::part).layer(DefaultBodyLimit::max(config.multipart_chunk_bytes)),
        )
        .route(
            "/upload/multipart/:upload_id/complete",
            post(multipart::complete),
        )
        .route_layer(middleware::from_fn_with_state(
            rate::Limit::upload_per_minute(config.rate_limit_upload),
            rate::check,
        ));
    let api = api
        .layer(DefaultBodyLimit::max(64 * 1024))
        .route_layer(middleware::from_fn_with_state(
            rate::Limit::per_minute(config.rate_limit_api),
            rate::check,
        ))
        .merge(uploads)
        .route("/health", get(routes::health))
        .fallback(|| async {
            error::api_error(axum::http::StatusCode::NOT_FOUND, "接口不存在")
        });
    Router::new()
        .route("/i/*key", get(delivery::direct_link))
        .route("/v/*key", get(delivery::image_variant))
        .route_layer(middleware::from_fn_with_state(app_state.clone(), image_access))
        .nest("/api", api)
        .route("/metrics", get(routes::metrics))
        .route_service("/c/:id", ServeFile::new("web/dist/index.html"))
        .fallback_service(
            ServeDir::new(PathBuf::from("web/dist")).append_index_html_on_directories(true),
        )
        .layer(DefaultBodyLimit::max(max_body))
        .layer(middleware::from_fn_with_state(policy,security_headers))
        .layer(middleware::from_fn_with_state(
            app_state.clone(),
            request_context,
        ))
        // The default trace span includes query strings and would log signed links.
        .layer(TraceLayer::new_for_http().make_span_with(|request: &Request<Body>| {
            tracing::debug_span!("request", method = %request.method(), version = ?request.version())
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
    request: Request<Body>,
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
    let api = request.uri().path().starts_with("/api/");
    let path = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or("static", |p| p.as_str())
        .to_owned();
    let started = std::time::Instant::now();
    let span = tracing::info_span!("http_request", request_id = %request_id, method = %method, path = %path);
    let mut response = next.run(request).instrument(span).await;
    let status = response.status();
    if api {
        no_store(&mut response);
    }
    state
        .metrics
        .observe_request(&method, &path, status.as_u16(), started);
    info!(request_id = %request_id, method = %method, path = %path, status = status.as_u16(), "HTTP request completed");
    if let Ok(value) = axum::http::HeaderValue::from_str(&request_id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

async fn security_headers(
    axum::extract::State(policy): axum::extract::State<axum::http::HeaderValue>,
    request: Request<Body>,
    next: Next,
) -> Response {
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
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(policy);
    response
}

#[cfg(test)]
mod delivery_tests;
