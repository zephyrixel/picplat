use crate::{
    links::{LinkPolicy, Referers, Signing},
    model::Kind,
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
    pub public_base_url: Option<String>,
    pub links: LinkPolicy,
    pub stats_db_path: Option<String>,
    pub catalog_db_path: String,
    pub purge_hook: Option<PurgeHook>,
    pub max_upload_bytes: u64,
    pub max_video_upload_bytes: u64,
    pub max_audio_upload_bytes: u64,
    pub thumbnail_max_dimension: u32,
    pub admin_token_hash: Option<String>,
    pub rate_limit_upload: u32,
    pub rate_limit_api: u32,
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
            public_base_url,
            links: LinkPolicy { signing, referers },
            stats_db_path: bool_env("ACCESS_STATS_ENABLED", false).then(|| {
                non_empty("ACCESS_STATS_DB_PATH")
                    .unwrap_or_else(|| "./data/picplat-stats.sqlite".into())
            }),
            catalog_db_path: env_or("CATALOG_DB_PATH", "./data/picplat-catalog.sqlite"),
            purge_hook,
            max_upload_bytes: upload_limit("MAX_UPLOAD_BYTES", 10),
            max_video_upload_bytes: upload_limit("MAX_VIDEO_UPLOAD_BYTES", 256),
            max_audio_upload_bytes: upload_limit("MAX_AUDIO_UPLOAD_BYTES", 64),
            thumbnail_max_dimension: env::var("THUMBNAIL_MAX_DIMENSION")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|value| (64..=2048).contains(value))
                .unwrap_or(640),
            admin_token_hash: non_empty("ADMIN_TOKEN").map(|v| crate::model::digest(v.as_bytes())),
            rate_limit_upload: env::var("RATE_LIMIT_UPLOAD_PER_MINUTE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            rate_limit_api: env::var("RATE_LIMIT_API_PER_MINUTE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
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
    pub fn max_bytes(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Image => self.max_upload_bytes,
            Kind::Video => self.max_video_upload_bytes,
            Kind::Audio => self.max_audio_upload_bytes,
        }
    }

    // The transport does not know the kind until we inspect the file.
    pub fn largest_upload(&self) -> u64 {
        self.max_upload_bytes
            .max(self.max_video_upload_bytes)
            .max(self.max_audio_upload_bytes)
    }

    pub fn storage_configured(&self) -> bool {
        self.bucket.is_some()
    }
}
fn upload_limit(name: &str, default_mib: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default_mib * 1024 * 1024)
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
    pub fn test_defaults(path: std::path::PathBuf) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 3000,
            bucket: None,
            region: "us-east-1".into(),
            endpoint: None,
            public_base_url: None,
            links: LinkPolicy::default(),
            stats_db_path: None,
            catalog_db_path: path
                .with_file_name("catalog.sqlite")
                .to_string_lossy()
                .into(),
            purge_hook: None,
            max_upload_bytes: 10 * 1024 * 1024,
            max_video_upload_bytes: 256 * 1024 * 1024,
            max_audio_upload_bytes: 64 * 1024 * 1024,
            thumbnail_max_dimension: 640,
            admin_token_hash: None,
            rate_limit_upload: 1,
            rate_limit_api: 1,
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
