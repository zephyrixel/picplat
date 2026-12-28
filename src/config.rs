use crate::{
    links::{LinkPolicy, Referers, Signing},
    model::Kind,
    purge::PurgeHook,
    watermark::Watermark,
};
use anyhow::Context;
use std::{env, str::FromStr};

const MIB: u64 = 1024 * 1024;

// Preserve the existing fallback for optional numeric and boolean settings.
// Invalid signing and referer settings remain startup errors.
fn parse<T: FromStr>(input: Option<String>) -> Option<T> {
    input?.parse().ok()
}

#[derive(Clone)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub bucket: Option<String>,
    pub region: String,
    pub endpoint: Option<String>,
    pub direct_upload: bool,
    pub direct_quota_bytes: u64,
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
    pub watermark: Watermark,
}
impl AppConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        Self::load(|key| env::var(key).ok())
    }

    fn load(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let non_empty = |name| get(name).filter(|v| !v.trim().is_empty());
        let env_or = |name, default: &str| get(name).unwrap_or_else(|| default.to_owned());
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
            port: parse(get("PORT")).unwrap_or(3000),
            bucket: non_empty("S3_BUCKET"),
            region: env_or("S3_REGION", "us-east-1"),
            endpoint: non_empty("S3_ENDPOINT"),
            direct_upload: parse(get("S3_DIRECT_UPLOAD")).unwrap_or(true),
            direct_quota_bytes: parse(get("DIRECT_UPLOAD_QUOTA_BYTES")).unwrap_or(2048 * MIB),
            links: LinkPolicy {
                public_base_url,
                signing,
                referers,
            },
            stats_db_path: parse(get("ACCESS_STATS_ENABLED"))
                .unwrap_or(false)
                .then(|| {
                    non_empty("ACCESS_STATS_DB_PATH")
                        .unwrap_or_else(|| "./data/picplat-stats.sqlite".into())
                }),
            catalog_db_path: env_or("CATALOG_DB_PATH", "./data/picplat-catalog.sqlite"),
            purge_hook,
            max_upload_bytes: parse(get("MAX_UPLOAD_BYTES")).unwrap_or(10 * MIB),
            max_video_upload_bytes: parse(get("MAX_VIDEO_UPLOAD_BYTES")).unwrap_or(256 * MIB),
            max_audio_upload_bytes: parse(get("MAX_AUDIO_UPLOAD_BYTES")).unwrap_or(64 * MIB),
            thumbnail_max_dimension: parse(get("THUMBNAIL_MAX_DIMENSION"))
                .filter(|value| (64..=2048).contains(value))
                .unwrap_or(640),
            admin_token_hash: non_empty("ADMIN_TOKEN").map(|v| crate::model::digest(v.as_bytes())),
            rate_limit_upload: parse(get("RATE_LIMIT_UPLOAD_PER_MINUTE")).unwrap_or(30),
            rate_limit_api: parse(get("RATE_LIMIT_API_PER_MINUTE")).unwrap_or(120),
            multipart_threshold_bytes: parse(get("MULTIPART_THRESHOLD_BYTES")).unwrap_or(8 * MIB),
            multipart_chunk_bytes: parse(get("MULTIPART_CHUNK_BYTES"))
                .filter(|value| (5 * 1024 * 1024..=100 * 1024 * 1024).contains(value))
                .unwrap_or(8 * 1024 * 1024),
            transcode_queue_db_path: env_or(
                "TRANSCODE_QUEUE_DB_PATH",
                "./data/picplat-transcode.sqlite",
            ),
            transcode_max_retries: parse(get("TRANSCODE_MAX_RETRIES")).unwrap_or(3),
            moderation_webhook_url: non_empty("MODERATION_WEBHOOK_URL"),
            moderation_sync: parse(get("MODERATION_SYNC")).unwrap_or(false),
            moderation_timeout_seconds: parse(get("MODERATION_TIMEOUT_SECONDS"))
                .unwrap_or(10)
                .clamp(1, 60),
            watermark: Watermark {
                scope: env_or("WATERMARK_SCOPE", "off").to_ascii_lowercase(),
                text: non_empty("WATERMARK_TEXT"),
                image_path: non_empty("WATERMARK_IMAGE_PATH"),
                position: env_or("WATERMARK_POSITION", "bottom-right").to_ascii_lowercase(),
                opacity: parse::<f32>(get("WATERMARK_OPACITY"))
                    .unwrap_or(0.35)
                    .clamp(0.0, 1.0),
                font_size: parse(get("WATERMARK_FONT_SIZE"))
                    .unwrap_or(24)
                    .clamp(8, 256),
                font_path: non_empty("WATERMARK_FONT_PATH"),
            },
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

    pub fn upload_origin(&self) -> Option<String> {
        if !self.direct_upload {
            return None;
        }
        let bucket = self.bucket.as_ref()?;
        let url = self.endpoint.clone().unwrap_or_else(|| {
            let host = if bucket.contains('.') {
                String::new()
            } else {
                format!("{bucket}.")
            };
            let suffix = if self.region.starts_with("cn-") {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            format!("https://{host}s3.{}.{suffix}", self.region)
        });
        Some(url::Url::parse(&url).ok()?.origin().ascii_serialization())
    }

    pub fn storage_configured(&self) -> bool {
        self.bucket.is_some()
    }
}

#[cfg(test)]
impl AppConfig {
    pub fn test_defaults() -> Self {
        Self::load(|key| match key {
            "HOST" => Some("127.0.0.1".into()),
            "CATALOG_DB_PATH" | "TRANSCODE_QUEUE_DB_PATH" => Some(":memory:".into()),
            _ => None,
        })
        .expect("default configuration is valid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_settings_keep_their_defaults_and_bounds() {
        let config = AppConfig::load(|key| {
            Some(
                match key {
                    "PORT" => "invalid",
                    "MAX_UPLOAD_BYTES" => "42",
                    "RATE_LIMIT_UPLOAD_PER_MINUTE" => "0",
                    "MULTIPART_CHUNK_BYTES" => "2048",
                    "THUMBNAIL_MAX_DIMENSION" => "4096",
                    "ACCESS_STATS_ENABLED" => "true",
                    "ACCESS_STATS_DB_PATH" => "  ",
                    "MODERATION_TIMEOUT_SECONDS" => "100",
                    "WATERMARK_FONT_SIZE" => "2",
                    "WATERMARK_OPACITY" => "3.2",
                    _ => return None,
                }
                .into(),
            )
        })
        .unwrap();
        assert_eq!(config.port, 3000);
        assert_eq!(config.max_bytes(Kind::Image), 42);
        assert_eq!(config.max_bytes(Kind::Audio), 64 * MIB);
        assert_eq!(config.largest_upload(), 256 * MIB);
        assert_eq!(config.rate_limit_upload, 0);
        assert_eq!(config.multipart_chunk_bytes, 8 * 1024 * 1024);
        assert_eq!(config.thumbnail_max_dimension, 640);
        assert_eq!(
            config.stats_db_path.as_deref(),
            Some("./data/picplat-stats.sqlite")
        );
        assert_eq!(config.moderation_timeout_seconds, 60);
        assert_eq!(config.watermark.font_size, 8);
        assert_eq!(config.watermark.opacity, 1.0);
    }

    #[test]
    fn invalid_link_policy_still_fails_startup() {
        assert!(
            AppConfig::load(|key| (key == "LINK_SIGNING_KEY").then(|| "short".into())).is_err()
        );
        assert!(AppConfig::load(|key| match key {
            "REFERER_ALLOWLIST" => Some("example.org".into()),
            "REFERER_ALLOW_EMPTY" => Some("maybe".into()),
            _ => None,
        })
        .is_err());
    }
}
