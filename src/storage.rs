use crate::{
    av,
    config::AppConfig,
    error::{api_error, ApiResult},
    format,
    keys::{self, thumbnail_key, variant_prefix},
    model::{Blob, Media},
};
use anyhow::Context;
use aws_config::{BehaviorVersion, Region};
use aws_credential_types::provider::{ProvideCredentials, SharedCredentialsProvider};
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
use object_store::{
    aws::{AmazonS3, AmazonS3Builder, AwsCredential},
    path::Path,
    signer::Signer,
    Attribute, Attributes, CredentialProvider, GetOptions, ObjectStore, ObjectStoreExt,
};
use std::{collections::HashMap, ops::Range, sync::Arc, time::Duration};
use tracing::{error, info};

mod direct;
pub use direct::{SignedPut, TTL};

// Use the SDK's refreshable credential chain (including roles and session
// tokens) for both object_store and the S3-specific control operations.
#[derive(Debug)]
struct Credentials(SharedCredentialsProvider);

#[async_trait::async_trait]
impl CredentialProvider for Credentials {
    type Credential = AwsCredential;
    async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
        let creds =
            self.0
                .provide_credentials()
                .await
                .map_err(|source| object_store::Error::Generic {
                    store: "AWS credentials",
                    source: Box::new(source),
                })?;
        Ok(Arc::new(AwsCredential {
            key_id: creds.access_key_id().into(),
            secret_key: creds.secret_access_key().into(),
            token: creds.session_token().map(str::to_owned),
        }))
    }
}

fn object_error(error: object_store::Error) -> crate::error::ApiError {
    if matches!(error, object_store::Error::NotFound { .. }) {
        return crate::error::missing();
    }
    error!(%error, "object store operation failed");
    api_error(StatusCode::BAD_GATEWAY, "对象存储操作失败")
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct MultipartPart {
    pub part_number: i32,
    pub etag: String,
    pub size: i64,
}

pub struct LegacyObject {
    pub bytes: Bytes,
    pub filename: Option<String>,
    pub uploaded: Option<String>,
}

#[derive(Clone)]
pub struct Storage {
    config: Arc<AppConfig>,
    client: Option<S3Client>,
    objects: Option<Arc<AmazonS3>>,
}

pub fn s3_error((status, body): crate::error::ApiError) -> anyhow::Error {
    anyhow::anyhow!("{status} {}", body.0)
}

impl Storage {
    pub fn new(
        config: Arc<AppConfig>,
        connection: Option<(S3Client, SharedCredentialsProvider)>,
    ) -> anyhow::Result<Self> {
        let (client, objects) = if let Some((client, provider)) = connection {
            let mut builder = AmazonS3Builder::new()
                .with_bucket_name(config.bucket.as_deref().context("missing S3 bucket")?)
                .with_region(config.region.clone())
                .with_credentials(Arc::new(Credentials(provider)))
                .with_disable_bulk_delete(true);
            if let Some(endpoint) = &config.endpoint {
                builder = builder
                    .with_endpoint(endpoint)
                    .with_allow_http(endpoint.starts_with("http://"));
            }
            (Some(client), Some(Arc::new(builder.build()?)))
        } else {
            (None, None)
        };
        Ok(Self {
            config,
            client,
            objects,
        })
    }

    pub async fn from_config(config: Arc<AppConfig>) -> anyhow::Result<Self> {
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
            Some((
                S3Client::from_conf(builder.build()),
                shared
                    .credentials_provider()
                    .context("missing AWS credentials provider")?,
            ))
        } else {
            None
        };
        if config.storage_configured() {
            info!(bucket = ?config.bucket, region = %config.region, "S3 storage configured")
        } else {
            info!("S3 is not configured. Server starts in read-only setup mode")
        }
        Self::new(config, client)
    }

    pub fn configured(&self) -> bool {
        self.config.storage_configured()
    }

    pub fn ensure_configured(&self, message: &str) -> ApiResult<()> {
        self.require_client(message).map(|_| ())
    }

    fn require_client(&self, message: &str) -> ApiResult<&S3Client> {
        self.client
            .as_ref()
            .ok_or_else(|| api_error(StatusCode::SERVICE_UNAVAILABLE, message))
    }

    fn bucket(&self) -> ApiResult<&str> {
        self.config.bucket.as_deref().ok_or_else(|| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "S3 未配置，请设置 S3_BUCKET 后重启服务",
            )
        })
    }

    // ObjectStore provides range/stream reads, writes, copy and deletes.
    // Keep S3's checksum HEAD and resumable multipart metadata in this adapter.
    pub(crate) fn objects(&self) -> ApiResult<&AmazonS3> {
        self.objects
            .as_deref()
            .ok_or_else(|| api_error(StatusCode::SERVICE_UNAVAILABLE, "S3 未配置"))
    }

    pub async fn presign_get(&self, key: &str) -> ApiResult<String> {
        self.objects()?
            .signed_url(
                http::Method::GET,
                &Path::from(key),
                Duration::from_secs(300),
            )
            .await
            .map(String::from)
            .map_err(object_error)
    }

    pub async fn prefix(&self, key: &str, size: u64, mime: &str) -> ApiResult<Bytes> {
        // Fixed-size headers cover most images, including all browser previews.
        let limit = match mime {
            "image/png" | "image/gif" | "image/webp" | "image/bmp" => 32,
            _ => 64 * 1024,
        };
        let range = 0..size.min(limit);
        let result = self
            .objects()?
            .get_opts(
                &Path::from(key),
                GetOptions::new().with_range(Some(range.clone())),
            )
            .await
            .map_err(object_error)?;
        if result.range != range || result.meta.size != size {
            return Err(api_error(StatusCode::BAD_GATEWAY, "对象存储返回的范围无效"));
        }
        result.bytes().await.map_err(object_error)
    }

    pub async fn deliver(
        &self,
        key: &str,
        mime: &str,
        range: Option<Range<u64>>,
    ) -> ApiResult<Response> {
        let partial = range.is_some();
        let object = self
            .objects()?
            .get_opts(&Path::from(key), GetOptions::new().with_range(range))
            .await
            .map_err(object_error)?;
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
            let range = &object.range;
            builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
                header::CONTENT_RANGE,
                format!(
                    "bytes {}-{}/{}",
                    range.start,
                    range.end - 1,
                    object.meta.size
                ),
            );
        }
        builder
            .header(
                header::CONTENT_LENGTH,
                object.range.end - object.range.start,
            )
            .body(Body::from_stream(object.into_stream()))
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

    pub async fn load_manifest(&self, key: &str) -> anyhow::Result<Media> {
        let object = self.read(key).await.map_err(s3_error)?;
        let encoded_name = object
            .metadata()
            .and_then(|m| m.get("display-name"))
            .cloned();
        let mut item: Media = serde_json::from_slice(&object.body.collect().await?.into_bytes())
            .with_context(|| format!("invalid media manifest {key}"))?;
        if let Some(name) = encoded_name {
            item.meta.display_name = String::from_utf8(URL_SAFE_NO_PAD.decode(name)?)?;
        }
        anyhow::ensure!(
            item.manifest_key() == key && keys::is_blob(&item.blob.key),
            "invalid manifest {key}"
        );
        Ok(item)
    }

    pub async fn load_legacy(&self, key: &str) -> anyhow::Result<LegacyObject> {
        let object = self.read(key).await.map_err(s3_error)?;
        Ok(LegacyObject {
            uploaded: object.last_modified().map(ToString::to_string),
            filename: object.metadata().and_then(|m| m.get("filename")).cloned(),
            bytes: object.body.collect().await?.into_bytes(),
        })
    }

    pub async fn put(
        &self,
        key: &str,
        bytes: impl Into<Bytes>,
        content_type: &str,
    ) -> ApiResult<()> {
        self.put_with_metadata(key, bytes.into(), content_type, None, HashMap::new())
            .await
    }

    async fn put_with_metadata(
        &self,
        key: &str,
        bytes: impl Into<Bytes>,
        content_type: &str,
        dimensions: Option<(u32, u32)>,
        metadata: HashMap<String, String>,
    ) -> ApiResult<()> {
        let mut attributes = Attributes::new();
        attributes.insert(Attribute::ContentType, content_type.to_owned().into());
        attributes.insert(Attribute::CacheControl, "private, no-store".into());
        if let Some((width, height)) = dimensions {
            attributes.insert(
                Attribute::Metadata("width".into()),
                width.to_string().into(),
            );
            attributes.insert(
                Attribute::Metadata("height".into()),
                height.to_string().into(),
            );
        }
        for (name, value) in metadata {
            attributes.insert(Attribute::Metadata(name.into()), value.into());
        }
        self.objects()?
            .put_opts(&Path::from(key), bytes.into().into(), attributes.into())
            .await
            .map_err(object_error)?;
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
        checksums: &[String],
    ) -> ApiResult<()> {
        if parts.is_empty() {
            return Err(api_error(StatusCode::BAD_REQUEST, "至少需要一个已上传分片"));
        }
        let client = self.require_client("S3 未配置，上传功能暂不可用")?;
        let bucket = self.bucket()?;
        let completed = parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                CompletedPart::builder()
                    .set_checksum_sha256(checksums.get(index).cloned())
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
            .set_if_none_match((!checksums.is_empty()).then(|| "*".to_owned()))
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
    async fn read(&self, key: &str) -> ApiResult<GetObjectOutput> {
        let client = self.require_client("S3 未配置，媒体暂不可用")?;
        client
            .get_object()
            .bucket(self.bucket()?)
            .key(key)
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

    // A decoder can seek (e.g. TIFF) or stop early (e.g. GIF frame 1).
    // The catalog already has the size, so no HEAD or temporary file is needed.
    pub async fn decode_image(&self, blob: &Blob) -> ApiResult<image::DynamicImage> {
        let meta = object_store::ObjectMeta {
            location: Path::from(blob.key.as_str()),
            size: blob.size as u64,
            last_modified: chrono::DateTime::UNIX_EPOCH,
            e_tag: None,
            version: None,
        };
        self.decode(meta, &blob.content_type).await
    }

    pub async fn decode_preview(&self, key: &str) -> ApiResult<image::DynamicImage> {
        let meta = self
            .objects()?
            .head(&Path::from(key))
            .await
            .map_err(object_error)?;
        self.decode(meta, "image/webp").await
    }

    async fn decode(
        &self,
        meta: object_store::ObjectMeta,
        mime: &str,
    ) -> ApiResult<image::DynamicImage> {
        let invalid = || api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "原图不是有效图片");
        let format = format::decoder(mime).ok_or_else(invalid)?;
        let store = self
            .objects
            .as_ref()
            .cloned()
            .ok_or_else(|| api_error(StatusCode::SERVICE_UNAVAILABLE, "S3 未配置"))?;
        let reader = object_store::buffered::BufReader::new(store, &meta);
        let input = tokio_util::io::SyncIoBridge::new(reader);
        tokio::task::spawn_blocking(move || {
            format::decode_reader(input, format, 16384, 128 * 1024 * 1024)
        })
        .await
        .map_err(|_| invalid())?
        .map_err(|_| invalid())
    }

    // Only the compatibility transport needs the entire staged multipart body.
    pub async fn get_object(&self, key: &str) -> ApiResult<Bytes> {
        self.objects()?
            .get(&Path::from(key))
            .await
            .map_err(object_error)?
            .bytes()
            .await
            .map_err(object_error)
    }

    /// Audio tags and embedded pictures are read from a bounded S3 range. The
    /// original is never staged or downloaded wholesale for a lazy preview.
    pub async fn audio_cover(&self, blob: &Blob) -> ApiResult<Option<image::DynamicImage>> {
        let bytes = self
            .prefix(&blob.key, blob.size as u64, &blob.content_type)
            .await?;
        av::audio_cover(&blob.content_type, bytes)
            .await
            .map_err(|error| api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, error.to_string()))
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
        if key.starts_with(keys::DIRECT_PREFIX) {
            for thumbnail in self.list(&keys::preview_prefix(key)).await? {
                self.delete(&thumbnail).await?;
            }
        } else {
            self.delete(&thumbnail_key(key)).await?;
        }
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
        self.objects()?
            .delete(&Path::from(key))
            .await
            .map_err(object_error)
    }
}
