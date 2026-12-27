use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
    links::encoded_key,
};
use aws_config::{BehaviorVersion, Region};
use aws_sdk_s3::{
    operation::get_object::GetObjectOutput,
    primitives::ByteStream,
    types::{CompletedMultipartUpload, CompletedPart},
    Client as S3Client,
};
use axum::{
    body::{Body, Bytes},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc};
use tracing::{debug, error, info};

#[derive(Clone, Debug)]
pub struct DedupHit {
    pub key: String,
    pub size: i64,
    pub content_type: String,
    pub uploaded_at: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct MultipartPart {
    pub part_number: i32,
    pub etag: String,
    pub size: i64,
}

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
    pub fn public_url(&self, path: &str) -> String {
        self.config
            .public_base_url
            .as_ref()
            .map(|base| format!("{}{}", base.trim_end_matches('/'), path))
            .unwrap_or_else(|| path.to_owned())
    }

    // Never expose a reusable S3 URL for a request subject to the link policy.
    pub async fn deliver(&self, key: &str) -> ApiResult<Response> {
        self.require_client("S3 未配置，直链暂不可用")?;
        if !self.config.links.protected() {
            let mut response = Redirect::temporary(&self.object_url(key)).into_response();
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            return Ok(response);
        }
        let object = self.read(key).await?;
        // Only serve inert image types inline on the application's origin.
        let content_type = object
            .content_type()
            .filter(|kind| {
                matches!(
                    *kind,
                    "image/jpeg" | "image/png" | "image/webp" | "image/gif"
                )
            })
            .unwrap_or("application/octet-stream");
        let mut builder = Response::builder().header(header::CONTENT_TYPE, content_type);
        if content_type == "application/octet-stream" {
            builder = builder.header(header::CONTENT_DISPOSITION, "attachment");
        }
        if let Some(size) = object.content_length() {
            builder = builder.header(header::CONTENT_LENGTH, size);
        }
        Ok(builder
            .body(Body::new(object.body.into_inner()))
            .expect("valid image response headers"))
    }

    pub fn object_url(&self, key: &str) -> String {
        let key = encoded_key(key);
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
        bytes: impl Into<ByteStream>,
        content_type: &str,
        dimensions: Option<(u32, u32)>,
    ) -> ApiResult<()> {
        self.put_with_metadata(key, bytes, content_type, dimensions, HashMap::new())
            .await
    }
    pub async fn put_with_metadata(
        &self,
        key: &str,
        bytes: impl Into<ByteStream>,
        content_type: &str,
        dimensions: Option<(u32, u32)>,
        metadata: HashMap<String, String>,
    ) -> ApiResult<()> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let mut request = client
            .put_object()
            .bucket(bucket)
            .key(key)
            .body(bytes.into())
            .content_type(content_type);
        request = request.cache_control(if self.config.links.protected() {
            "private, no-store"
        } else {
            "public, max-age=31536000, immutable"
        });
        if let Some((width, height)) = dimensions {
            request = request
                .metadata("width", width.to_string())
                .metadata("height", height.to_string());
        }
        for (name, value) in metadata {
            request = request.metadata(name, value);
        }
        request.send().await.map_err(|e| {
            error!(error = %e, key, "S3 upload failed");
            api_error(StatusCode::BAD_GATEWAY, "对象存储上传失败，请检查 S3 配置")
        })?;
        Ok(())
    }

    pub async fn create_multipart_upload(
        &self,
        key: &str,
        content_type: &str,
        metadata: HashMap<String, String>,
    ) -> ApiResult<String> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let mut request = client
            .create_multipart_upload()
            .bucket(bucket)
            .key(key)
            .content_type(content_type)
            .cache_control(if self.config.links.protected() {
                "private, no-store"
            } else {
                "public, max-age=31536000, immutable"
            });
        for (name, value) in metadata {
            request = request.metadata(name, value);
        }
        request
            .send()
            .await
            .map_err(|error| {
                error!(error = %error, key, "S3 multipart initiation failed");
                api_error(StatusCode::BAD_GATEWAY, "对象存储分片上传初始化失败")
            })?
            .upload_id
            .ok_or_else(|| api_error(StatusCode::BAD_GATEWAY, "对象存储未返回分片上传 ID"))
    }

    pub async fn upload_multipart_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: i32,
        bytes: Bytes,
    ) -> ApiResult<MultipartPart> {
        if !(1..=10_000).contains(&part_number) {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                "分片编号必须在 1 到 10000 之间",
            ));
        }
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        let response = client
            .upload_part()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .part_number(part_number)
            .body(ByteStream::from(bytes))
            .send()
            .await
            .map_err(|error| {
                error!(error = %error, key, part_number, "S3 multipart part upload failed");
                api_error(StatusCode::BAD_GATEWAY, "对象存储分片上传失败")
            })?;
        let etag = response
            .e_tag
            .ok_or_else(|| api_error(StatusCode::BAD_GATEWAY, "对象存储未返回分片校验值"))?;
        Ok(MultipartPart {
            part_number,
            etag,
            size,
        })
    }

    pub async fn list_multipart_parts(
        &self,
        key: &str,
        upload_id: &str,
    ) -> ApiResult<Vec<MultipartPart>> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let response = client
            .list_parts()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .send()
            .await
            .map_err(|error| {
                error!(error = %error, key, "S3 multipart parts listing failed");
                api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期")
            })?;
        Ok(response
            .parts
            .unwrap_or_default()
            .into_iter()
            .filter_map(|part| {
                Some(MultipartPart {
                    part_number: part.part_number?,
                    etag: part.e_tag?,
                    size: part.size.unwrap_or_default(),
                })
            })
            .collect())
    }

    pub async fn complete_multipart_upload(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[MultipartPart],
    ) -> ApiResult<()> {
        if parts.is_empty() {
            return Err(api_error(StatusCode::BAD_REQUEST, "至少需要一个已上传分片"));
        }
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let completed = parts
            .iter()
            .map(|part| {
                CompletedPart::builder()
                    .part_number(part.part_number)
                    .e_tag(&part.etag)
                    .build()
            })
            .collect::<Vec<_>>();
        let multipart = CompletedMultipartUpload::builder()
            .set_parts(Some(completed))
            .build();
        client
            .complete_multipart_upload()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .multipart_upload(multipart)
            .send()
            .await
            .map_err(|error| {
                error!(error = %error, key, "S3 multipart completion failed");
                api_error(StatusCode::BAD_GATEWAY, "对象存储分片合并失败")
            })?;
        Ok(())
    }

    pub async fn abort_multipart_upload(&self, key: &str, upload_id: &str) -> ApiResult<()> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        client
            .abort_multipart_upload()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .send()
            .await
            .map_err(|error| {
                error!(error = %error, key, "S3 multipart abort failed");
                api_error(StatusCode::BAD_GATEWAY, "清理未完成分片失败")
            })?;
        Ok(())
    }
    pub async fn find_by_sha256(&self, digest: &str) -> ApiResult<Option<DedupHit>> {
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let index_key = sha256_index_key(digest);
        let response = match client
            .head_object()
            .bucket(bucket)
            .key(&index_key)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                debug!(error = %error, key = %index_key, "S3 SHA-256 index miss");
                return Ok(None);
            }
        };
        let metadata = response.metadata().cloned().unwrap_or_default();
        let Some(key) = metadata_value(&metadata, "original-key") else {
            return Ok(None);
        };
        if client
            .head_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .is_err()
        {
            debug!(key, "S3 SHA-256 index points to a missing object");
            return Ok(None);
        }
        let uploaded_at = metadata_value(&metadata, "uploaded-at")
            .map(ToOwned::to_owned)
            .or_else(|| response.last_modified().map(|value| value.to_string()))
            .unwrap_or_default();
        Ok(Some(DedupHit {
            key: key.to_owned(),
            size: metadata_value(&metadata, "size")
                .and_then(|value| value.parse().ok())
                .or_else(|| response.content_length())
                .unwrap_or(0),
            content_type: metadata_value(&metadata, "content-type")
                .unwrap_or("application/octet-stream")
                .to_owned(),
            uploaded_at,
            width: metadata_value(&metadata, "width").and_then(|value| value.parse().ok()),
            height: metadata_value(&metadata, "height").and_then(|value| value.parse().ok()),
        }))
    }
    pub async fn object_exists(&self, key: &str) -> bool {
        let Some(client) = self.client.as_ref() else {
            return false;
        };
        let Some(bucket) = self.config.bucket.as_deref() else {
            return false;
        };
        client
            .head_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .is_ok()
    }
    pub async fn object_size(&self, key: &str) -> Option<i64> {
        let client = self.client.as_ref()?;
        let bucket = self.config.bucket.as_deref()?;
        client
            .head_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .ok()
            .and_then(|response| response.content_length())
    }
    async fn read(&self, key: &str) -> ApiResult<GetObjectOutput> {
        let client = self.require_client("S3 未配置，图片暂不可用")?;
        client
            .get_object()
            .bucket(self.bucket()?)
            .key(key)
            .send()
            .await
            .map_err(|error| {
                if self.config.links.protected()
                    && error
                        .raw_response()
                        .is_some_and(|res| res.status().as_u16() == 404)
                {
                    api_error(StatusCode::NOT_FOUND, "图片不存在")
                } else {
                    error!(%error, key, "S3 object read failed");
                    api_error(StatusCode::BAD_GATEWAY, "无法读取原图，请检查 S3 配置")
                }
            })
    }

    pub async fn get_object(&self, key: &str) -> ApiResult<Bytes> {
        self.read(key)
            .await?
            .body
            .collect()
            .await
            .map(|body| body.into_bytes())
            .map_err(|error| {
                error!(error = %error, key, "S3 object stream failed");
                api_error(StatusCode::BAD_GATEWAY, "读取原图失败")
            })
    }
    pub async fn put_sha256_index(
        &self,
        digest: &str,
        key: &str,
        size: i64,
        content_type: &str,
        uploaded_at: &str,
        dimensions: Option<(u32, u32)>,
    ) -> ApiResult<()> {
        let mut metadata = HashMap::from([
            ("original-key".to_owned(), key.to_owned()),
            ("sha256".to_owned(), digest.to_owned()),
            ("size".to_owned(), size.to_string()),
            ("content-type".to_owned(), content_type.to_owned()),
            ("uploaded-at".to_owned(), uploaded_at.to_owned()),
        ]);
        if let Some((width, height)) = dimensions {
            metadata.insert("width".to_owned(), width.to_string());
            metadata.insert("height".to_owned(), height.to_string());
        }
        self.put_with_metadata(
            &sha256_index_key(digest),
            Vec::new(),
            "application/x-picplat-index",
            None,
            metadata,
        )
        .await
    }
    pub async fn sha256_for_object(&self, key: &str) -> Option<String> {
        let client = self.client.as_ref()?;
        let bucket = self.config.bucket.as_deref()?;
        let response = client
            .head_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .ok()?;
        response
            .metadata()
            .and_then(|metadata| metadata_value(metadata, "sha256"))
            .map(ToOwned::to_owned)
    }
    pub async fn delete_sha256_index(&self, digest: &str) -> ApiResult<()> {
        self.delete(&sha256_index_key(digest)).await
    }
    pub async fn delete_variants(&self, source_key: &str) -> ApiResult<()> {
        let client = self.require_client("S3 未配置，删除功能暂不可用")?;
        let bucket = self.bucket()?;
        let prefix = variant_prefix(source_key);
        let mut continuation = None;
        loop {
            let mut request = client
                .list_objects_v2()
                .bucket(bucket)
                .prefix(&prefix)
                .max_keys(1000);
            if let Some(token) = continuation.as_deref() {
                request = request.continuation_token(token);
            }
            let response = request.send().await.map_err(|error| {
                error!(error = %error, source_key, "S3 variant list failed");
                api_error(StatusCode::BAD_GATEWAY, "图片变体缓存清理失败")
            })?;
            for object in response.contents.unwrap_or_default() {
                if let Some(key) = object.key {
                    client
                        .delete_object()
                        .bucket(bucket)
                        .key(key)
                        .send()
                        .await
                        .map_err(|error| {
                            error!(error = %error, source_key, "S3 variant delete failed");
                            api_error(StatusCode::BAD_GATEWAY, "图片变体缓存清理失败")
                        })?;
                }
            }
            continuation = response.next_continuation_token;
            if continuation.is_none() {
                break;
            }
        }
        Ok(())
    }
    pub async fn readiness(&self) -> Result<(), String> {
        let client = self.client.as_ref().ok_or_else(|| "S3 未配置".to_owned())?;
        let bucket = self
            .config
            .bucket
            .as_deref()
            .ok_or_else(|| "S3_BUCKET 未配置".to_owned())?;
        client
            .head_bucket()
            .bucket(bucket)
            .send()
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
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

pub fn sha256_index_key(digest: &str) -> String {
    format!("_index/sha256/{digest}")
}

pub fn thumbnail_key(key: &str) -> String {
    format!("_thumbs/{key}.webp")
}

pub fn variant_prefix(key: &str) -> String {
    format!("_variants/{:x}/", Sha256::digest(key.as_bytes()))
}

fn metadata_value<'a>(metadata: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    metadata
        .get(name)
        .or_else(|| metadata.get(&name.to_ascii_lowercase()))
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::sha256_index_key;

    #[test]
    fn sha256_indexes_use_a_private_namespace() {
        assert_eq!(sha256_index_key("abc123"), "_index/sha256/abc123");
    }
}
