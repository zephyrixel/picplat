use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
    format,
    model::{Blob, Media},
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
    http::{header, StatusCode},
    response::Response,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc};
use tracing::{error, info};

#[derive(Clone, Debug, serde::Serialize)]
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

    pub async fn deliver(
        &self,
        key: &str,
        mime: &str,
        range: Option<String>,
    ) -> ApiResult<Response> {
        let partial = range.is_some();
        let object = self.read_range(key, range).await?;
        // Use the catalog's sniffed MIME, never object headers or URL suffixes.
        let mut builder = Response::builder();
        if format::kind_for(mime).is_some() {
            builder = builder.header(header::CONTENT_TYPE, mime);
        } else {
            builder = builder
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_DISPOSITION, "attachment");
        }
        if mime == format::SVG {
            builder = builder.header(header::CONTENT_SECURITY_POLICY,
                "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; frame-ancestors 'none'");
        }
        if partial {
            let range = object.content_range().ok_or_else(|| {
                api_error(StatusCode::BAD_GATEWAY, "对象存储未返回请求的字节范围")
            })?;
            builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, range);
        }
        if let Some(size) = object.content_length() {
            builder = builder.header(header::CONTENT_LENGTH, size);
        }
        builder
            .body(Body::new(object.body.into_inner()))
            .map_err(|_| api_error(StatusCode::BAD_GATEWAY, "对象存储响应头无效"))
    }

    pub async fn save_blob(&self, blob: &Blob, bytes: Bytes) -> ApiResult<()> {
        let metadata = HashMap::from([("sha256".into(), blob.sha256.clone())]);
        self.put_with_metadata(
            &blob.key,
            bytes,
            &blob.content_type,
            blob.width.zip(blob.height),
            metadata,
        )
        .await
    }

    // Mutable metadata belongs to the media, never to a shared blob. The
    // private manifest also carries the token hash and legacy link for recovery.
    pub async fn save_manifest(&self, media: &Media) -> ApiResult<()> {
        let metadata = HashMap::from([(
            "display-name".into(),
            URL_SAFE_NO_PAD.encode(&media.meta.display_name),
        )]);
        self.put_with_metadata(
            &media.manifest_key(),
            serde_json::to_vec(media).expect("media is serializable"),
            "application/json",
            None,
            metadata,
        )
        .await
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
    async fn put_with_metadata(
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
        request = request.cache_control("private, no-store");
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

    pub async fn create_multipart_upload(&self, key: &str) -> ApiResult<String> {
        self.require_client("S3 未配置，上传功能暂不可用")?
            .create_multipart_upload()
            .bucket(self.bucket()?)
            .key(key)
            .content_type("application/octet-stream")
            .cache_control("private, no-store")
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
        let mut pages = client
            .list_parts()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .into_paginator()
            .send();
        let mut parts = Vec::new();
        while let Some(page) = pages.next().await {
            let page = page.map_err(|error| {
                if error
                    .raw_response()
                    .is_some_and(|r| r.status().as_u16() == 404)
                {
                    return api_error(StatusCode::NOT_FOUND, "分片上传不存在或已过期");
                }
                error!(%error,key,"S3 multipart parts listing failed");
                api_error(StatusCode::BAD_GATEWAY, "读取分片列表失败")
            })?;
            parts.extend(page.parts.into_iter().flatten().filter_map(|part| {
                Some(MultipartPart {
                    part_number: part.part_number?,
                    etag: part.e_tag?,
                    size: part.size?,
                })
            }));
        }
        Ok(parts)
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
        match client
            .abort_multipart_upload()
            .bucket(bucket)
            .key(key)
            .upload_id(upload_id)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(e) if e.as_service_error().is_some_and(|e| e.is_no_such_upload()) => Ok(()),
            Err(error) => {
                error!(%error, "S3 multipart abort failed");
                Err(api_error(StatusCode::BAD_GATEWAY, "清理未完成分片失败"))
            }
        }
    }
    pub async fn read(&self, key: &str) -> ApiResult<GetObjectOutput> {
        self.read_range(key, None).await
    }

    async fn read_range(&self, key: &str, range: Option<String>) -> ApiResult<GetObjectOutput> {
        let client = self.require_client("S3 未配置，媒体暂不可用")?;
        client
            .get_object()
            .bucket(self.bucket()?)
            .key(key)
            .set_range(range)
            .send()
            .await
            .map_err(|error| {
                if error
                    .raw_response()
                    .is_some_and(|res| res.status().as_u16() == 404)
                {
                    api_error(StatusCode::NOT_FOUND, "媒体不存在")
                } else {
                    error!(%error, key, "S3 object read failed");
                    api_error(StatusCode::BAD_GATEWAY, "无法读取文件，请检查 S3 配置")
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
                api_error(StatusCode::BAD_GATEWAY, "读取文件失败")
            })
    }
    pub async fn list(&self, prefix: &str) -> ApiResult<Vec<String>> {
        let client = self.require_client("S3 未配置")?;
        let mut pages = client
            .list_objects_v2()
            .bucket(self.bucket()?)
            .prefix(prefix)
            .into_paginator()
            .send();
        let mut keys = Vec::new();
        while let Some(page) = pages.next().await {
            let page = page.map_err(|error| {
                error!(%error, "S3 listing failed");
                api_error(StatusCode::BAD_GATEWAY, "对象存储列表读取失败")
            })?;
            keys.extend(page.contents.into_iter().flatten().filter_map(|v| v.key));
        }
        Ok(keys)
    }

    pub async fn remove_blob(&self, key: &str) -> ApiResult<()> {
        for variant in self.list(&variant_prefix(key)).await? {
            self.delete(&variant).await?;
        }
        self.delete(&thumbnail_key(key)).await?;
        self.delete(key).await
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

pub fn thumbnail_key(key: &str) -> String {
    format!("_thumbs/{key}.webp")
}

pub fn variant_prefix(key: &str) -> String {
    format!("_variants/{:x}/", Sha256::digest(key.as_bytes()))
}
