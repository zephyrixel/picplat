use crate::{
    links::{LinkPolicy, Referers, Signing},
    purge::PurgeHook,
};
use anyhow::Context;
use std::env;

#[derive(Clone)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub bucket: Option<String>,
    pub region: String,
    pub endpoint: Option<String>,
    pub s3_public_base_url: Option<String>,
    pub public_base_url: Option<String>,
    pub links: LinkPolicy,
    pub stats_db_path: Option<String>,
    pub catalog_db_path: String,
    pub purge_hook: Option<PurgeHook>,
    pub max_upload_bytes: u64,
    pub thumbnail_max_dimension: u32,
    pub allow_non_image: bool,
    pub allow_anonymous_upload: bool,
    pub upload_token: Option<String>,
    pub auth_enabled: bool,
    pub auth_db_path: String,
    pub bootstrap_username: Option<String>,
    pub bootstrap_password: Option<String>,
    pub auth_cookie_secure: bool,
    pub auth_session_hours: i64,
    pub user_quota_bytes: u64,
    pub user_quota_files: u64,
    pub rate_limit_upload: u32,
    pub rate_limit_api: u32,
    pub rate_limit_login: u32,
    pub multipart_threshold_bytes: u64,
    pub multipart_chunk_bytes: usize,
    pub transcode_queue_db_path: String,
    pub transcode_max_retries: u32,
    pub moderation_webhook_url: Option<String>,
    pub moderation_sync: bool,
    pub moderation_timeout_seconds: u64,
    pub watermark_scope: String,
    pub watermark_text: Option<String>,
    pub watermark_image_path: Option<String>,
    pub watermark_position: String,
    pub watermark_opacity: f32,
    pub watermark_font_size: u32,
    pub watermark_font_path: Option<String>,
}
impl AppConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let public_base_url = non_empty("PUBLIC_BASE_URL");
        let signing = non_empty("LINK_SIGNING_KEY")
            .map(|key| {
                let ttl = env_or("LINK_TTL_SECONDS", "86400")
                    .parse()
                    .context("invalid LINK_TTL_SECONDS")?;
                Signing::new(&key, ttl)
            })
            .transpose()?;
        let referers = non_empty("REFERER_ALLOWLIST")
            .map(|list| {
                let allow_empty = env_or("REFERER_ALLOW_EMPTY", "true")
                    .parse()
                    .context("invalid REFERER_ALLOW_EMPTY")?;
                Referers::new(&list, allow_empty, public_base_url.as_deref())
            })
            .transpose()?;
        let purge_hook = non_empty("CDN_PURGE_URL")
            .map(|url| {
                PurgeHook::new(
                    &url,
                    &env_or("CDN_PURGE_METHOD", "POST"),
                    non_empty("CDN_PURGE_TOKEN").as_deref(),
                )
            })
            .transpose()?;
        Ok(Self {
            host: env_or("HOST", "0.0.0.0"),
            port: env::var("PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3000),
            bucket: non_empty("S3_BUCKET"),
            region: env_or("S3_REGION", "us-east-1"),
            endpoint: non_empty("S3_ENDPOINT"),
            s3_public_base_url: non_empty("S3_PUBLIC_BASE_URL"),
            public_base_url,
            links: LinkPolicy { signing, referers },
            stats_db_path: bool_env("ACCESS_STATS_ENABLED", false).then(|| {
                non_empty("ACCESS_STATS_DB_PATH")
                    .unwrap_or_else(|| "./data/picplat-stats.sqlite".into())
            }),
            catalog_db_path: env_or("CATALOG_DB_PATH", "./data/picplat-catalog.sqlite"),
            purge_hook,
            max_upload_bytes: env::var("MAX_UPLOAD_BYTES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10 * 1024 * 1024),
            thumbnail_max_dimension: env::var("THUMBNAIL_MAX_DIMENSION")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|value| (64..=2048).contains(value))
                .unwrap_or(640),
            allow_non_image: bool_env("ALLOW_NON_IMAGE", false),
            allow_anonymous_upload: bool_env("ALLOW_ANONYMOUS_UPLOAD", true),
            upload_token: non_empty("UPLOAD_TOKEN"),
            auth_enabled: bool_env("AUTH_ENABLED", false),
            auth_db_path: env_or("AUTH_DB_PATH", "./data/picplat-auth.sqlite"),
            bootstrap_username: non_empty("AUTH_ADMIN_USERNAME"),
            bootstrap_password: non_empty("AUTH_ADMIN_PASSWORD"),
            auth_cookie_secure: bool_env("AUTH_COOKIE_SECURE", false),
            auth_session_hours: env::var("AUTH_SESSION_HOURS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(24),
            user_quota_bytes: env::var("USER_QUOTA_BYTES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            user_quota_files: env::var("USER_QUOTA_FILES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            rate_limit_upload: env::var("RATE_LIMIT_UPLOAD_PER_MINUTE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            rate_limit_api: env::var("RATE_LIMIT_API_PER_MINUTE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
            rate_limit_login: env::var("RATE_LIMIT_LOGIN_PER_MINUTE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            multipart_threshold_bytes: env::var("MULTIPART_THRESHOLD_BYTES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(8 * 1024 * 1024),
            multipart_chunk_bytes: env::var("MULTIPART_CHUNK_BYTES")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|value| (5 * 1024 * 1024..=100 * 1024 * 1024).contains(value))
                .unwrap_or(8 * 1024 * 1024),
            transcode_queue_db_path: env_or(
                "TRANSCODE_QUEUE_DB_PATH",
                "./data/picplat-transcode.sqlite",
            ),
            transcode_max_retries: env::var("TRANSCODE_MAX_RETRIES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            moderation_webhook_url: non_empty("MODERATION_WEBHOOK_URL"),
            moderation_sync: bool_env("MODERATION_SYNC", false),
            moderation_timeout_seconds: env::var("MODERATION_TIMEOUT_SECONDS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10)
                .clamp(1, 60),
            watermark_scope: env_or("WATERMARK_SCOPE", "off").to_ascii_lowercase(),
            watermark_text: non_empty("WATERMARK_TEXT"),
            watermark_image_path: non_empty("WATERMARK_IMAGE_PATH"),
            watermark_position: env_or("WATERMARK_POSITION", "bottom-right").to_ascii_lowercase(),
            watermark_opacity: env::var("WATERMARK_OPACITY")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(0.35)
                .clamp(0.0, 1.0),
            watermark_font_size: env::var("WATERMARK_FONT_SIZE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(24)
                .clamp(8, 256),
            watermark_font_path: non_empty("WATERMARK_FONT_PATH"),
        })
    }
    pub fn storage_configured(&self) -> bool {
        self.bucket.is_some()
    }
}
fn env_or(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_owned())
}
fn non_empty(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}
fn bool_env(name: &str, default: bool) -> bool {
    env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[cfg(test)]
impl AppConfig {
    pub fn test_auth_defaults(path: std::path::PathBuf) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 3000,
            bucket: None,
            region: "us-east-1".into(),
            endpoint: None,
            s3_public_base_url: None,
            public_base_url: None,
            links: LinkPolicy::default(),
            stats_db_path: None,
            catalog_db_path: path
                .with_file_name("catalog.sqlite")
                .to_string_lossy()
                .into(),
            purge_hook: None,
            max_upload_bytes: 10 * 1024 * 1024,
            thumbnail_max_dimension: 640,
            allow_non_image: false,
            allow_anonymous_upload: true,
            upload_token: None,
            auth_enabled: true,
            auth_db_path: path.to_string_lossy().into(),
            bootstrap_username: Some(format!("user_{}", uuid::Uuid::new_v4())),
            bootstrap_password: Some(format!("pw_{}", uuid::Uuid::new_v4())),
            auth_cookie_secure: false,
            auth_session_hours: 24,
            user_quota_bytes: 5,
            user_quota_files: 1,
            rate_limit_upload: 1,
            rate_limit_api: 1,
            rate_limit_login: 1,
            multipart_threshold_bytes: 8 * 1024 * 1024,
            multipart_chunk_bytes: 8 * 1024 * 1024,
            transcode_queue_db_path: path
                .with_file_name("transcode.sqlite")
                .to_string_lossy()
                .into(),
            transcode_max_retries: 3,
            moderation_webhook_url: None,
            moderation_sync: false,
            moderation_timeout_seconds: 10,
            watermark_scope: "off".into(),
            watermark_text: None,
            watermark_image_path: None,
            watermark_position: "bottom-right".into(),
            watermark_opacity: 0.35,
            watermark_font_size: 24,
            watermark_font_path: None,
        }
    }
}
