use std::env;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub bucket: Option<String>,
    pub region: String,
    pub endpoint: Option<String>,
    pub s3_public_base_url: Option<String>,
    pub public_base_url: Option<String>,
    pub max_upload_bytes: u64,
    pub thumbnail_max_dimension: u32,
    pub allow_non_image: bool,
    pub allow_anonymous_upload: bool,
    pub upload_token: Option<String>,
}
impl AppConfig {
    pub fn from_env() -> Self {
        Self {
            host: env_or("HOST", "0.0.0.0"),
            port: env::var("PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3000),
            bucket: non_empty("S3_BUCKET"),
            region: env_or("S3_REGION", "us-east-1"),
            endpoint: non_empty("S3_ENDPOINT"),
            s3_public_base_url: non_empty("S3_PUBLIC_BASE_URL"),
            public_base_url: non_empty("PUBLIC_BASE_URL"),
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
        }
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
