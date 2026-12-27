use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
};
use aws_config::{BehaviorVersion, Region};
use aws_sdk_s3::{primitives::ByteStream, Client as S3Client};
use axum::http::StatusCode;
use std::sync::Arc;
use tracing::{error, info};

#[derive(Clone)]
pub struct Storage {
    pub config: Arc<AppConfig>,
    pub client: Option<S3Client>,
}
impl Storage {
    pub async fn from_config(config: Arc<AppConfig>) -> Self {
        let client = if config.storage_configured() {
            let region = Region::new(config.region.clone());
            let shared = aws_config::defaults(BehaviorVersion::latest())
                .region(region.clone())
                .load()
                .await;
            let mut builder = aws_sdk_s3::config::Builder::from(&shared)
                .region(region)
                .force_path_style(config.endpoint.is_some());
            if let Some(endpoint) = &config.endpoint {
                builder = builder.endpoint_url(endpoint);
            }
            Some(S3Client::from_conf(builder.build()))
        } else {
            None
        };
        if config.storage_configured() {
            info!(bucket = ?config.bucket, region = %config.region, "S3 storage configured")
        } else {
            info!("S3 is not configured. Server starts in read-only setup mode")
        }
        Self { config, client }
    }
    pub fn require_client(&self, message: &str) -> ApiResult<&S3Client> {
        self.client
            .as_ref()
            .ok_or_else(|| api_error(StatusCode::SERVICE_UNAVAILABLE, message))
    }
    pub fn bucket(&self) -> ApiResult<&str> {
        self.config.bucket.as_deref().ok_or_else(|| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "S3 未配置，请设置 S3_BUCKET 后重启服务",
            )
        })
    }
    pub fn public_link(&self, key: &str) -> String {
        let path = format!("/i/{key}");
        self.config
            .public_base_url
            .as_ref()
            .map(|base| format!("{}{}", base.trim_end_matches('/'), path))
            .unwrap_or(path)
    }
    pub fn object_url(&self, key: &str) -> String {
        if let Some(base) = &self.config.s3_public_base_url {
            return format!("{}/{}", base.trim_end_matches('/'), key);
        }
        if let Some(endpoint) = &self.config.endpoint {
            return format!(
                "{}/{}/{}",
                endpoint.trim_end_matches('/'),
                self.config.bucket.as_deref().unwrap_or_default(),
                key
            );
        }
        format!(
            "https://{}.s3.{}.amazonaws.com/{}",
            self.config.bucket.as_deref().unwrap_or_default(),
            self.config.region,
            key
        )
    }
    pub async fn put(
        &self,
        key: &str,
        bytes: Vec<u8>,
        content_type: &str,
        dimensions: Option<(u32, u32)>,
    ) -> ApiResult<()> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let mut request = client
            .put_object()
            .bucket(bucket)
            .key(key)
            .body(ByteStream::from(bytes))
            .content_type(content_type);
        request = request.cache_control("public, max-age=31536000, immutable");
        if let Some((width, height)) = dimensions {
            request = request
                .metadata("width", width.to_string())
                .metadata("height", height.to_string());
        }
        request.send().await.map_err(|e| {
            error!(error = %e, key, "S3 upload failed");
            api_error(StatusCode::BAD_GATEWAY, "对象存储上传失败，请检查 S3 配置")
        })?;
        Ok(())
    }
    pub async fn delete(&self, key: &str) -> ApiResult<()> {
        let client = self.require_client("S3 未配置，删除功能暂不可用")?;
        let bucket = self.bucket()?;
        client
            .delete_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| {
                error!(error = %e, key, "S3 delete failed");
                api_error(StatusCode::BAD_GATEWAY, "对象删除失败")
            })?;
        Ok(())
    }
}
