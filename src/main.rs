mod config;
mod error;
mod routes;
mod storage;

use axum::{
    extract::DefaultBodyLimit,
    routing::{get, post},
    Router,
};
use config::AppConfig;
use routes::{delete_images, direct_link, health, list_images, upload, AppState};
use std::{path::PathBuf, sync::Arc};
use tokio::net::TcpListener;
use tower_http::{services::ServeDir, trace::TraceLayer};
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let config = Arc::new(AppConfig::from_env());
    let storage = storage::Storage::from_config(config.clone()).await;
    let max_body =
        usize::try_from(config.max_upload_bytes.saturating_add(1024 * 1024)).unwrap_or(usize::MAX);
    let addr = format!("{}:{}", config.host, config.port);
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/upload", post(upload))
        .route("/api/images", get(list_images).delete(delete_images))
        .route("/i/*key", get(direct_link))
        .fallback_service(
            ServeDir::new(PathBuf::from("web/dist")).append_index_html_on_directories(true),
        )
        .layer(DefaultBodyLimit::max(max_body))
        .layer(TraceLayer::new_for_http())
        .with_state(AppState { config, storage });
    let listener = TcpListener::bind(&addr).await?;
    info!(address = %addr, "picplat server listening");
    axum::serve(listener, app).await?;
    Ok(())
}
