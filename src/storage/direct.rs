use super::*;
use aws_sdk_s3::types::{ChecksumAlgorithm, ChecksumMode};
use serde::Serialize;

pub const TTL: u64 = 900;

#[derive(Serialize)]
pub struct SignedPut {
    url: String,
    headers: HashMap<String, String>,
}

impl Storage {
    pub async fn sign_put(
        &self,
        key: &str,
        size: u64,
        mime: &str,
        checksum: &str,
        part: Option<(&str, usize)>,
    ) -> ApiResult<SignedPut> {
        // object_store omits Content-Length from canonical headers. The S3
        // presigner binds it too. The browser supplies it from Blob.size.
        let client = self.require_client("S3 未配置")?;
        let bucket = self.bucket()?;
        let config = aws_sdk_s3::presigning::PresigningConfig::expires_in(Duration::from_secs(TTL))
            .expect("15 minute signature");
        let signing_error = || api_error(StatusCode::BAD_GATEWAY, "签发上传地址失败");
        let request = if let Some((id, number)) = part {
            let content_type = mime.to_owned();
            client
                .upload_part()
                .bucket(bucket)
                .key(key)
                .upload_id(id)
                .part_number(number as i32)
                .content_length(size as i64)
                .checksum_sha256(checksum)
                .customize()
                .mutate_request(move |req| {
                    req.headers_mut()
                        .insert("content-type", content_type.clone());
                })
                .presigned(config)
                .await
                .map_err(|_| signing_error())?
        } else {
            client
                .put_object()
                .bucket(bucket)
                .key(key)
                .if_none_match("*")
                .content_length(size as i64)
                .content_type(mime)
                .checksum_sha256(checksum)
                .presigned(config)
                .await
                .map_err(|_| signing_error())?
        };
        let headers = request
            .headers()
            .filter(|(name, _)| !matches!(*name, "host" | "content-length"))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        Ok(SignedPut {
            url: request.uri().to_owned(),
            headers,
        })
    }

    pub async fn start_direct_parts(&self, key: &str, mime: &str) -> ApiResult<String> {
        self.require_client("S3 未配置")?
            .create_multipart_upload()
            .bucket(self.bucket()?)
            .key(key)
            .content_type(mime)
            .cache_control("private, no-store")
            .checksum_algorithm(ChecksumAlgorithm::Sha256)
            .send()
            .await
            .map_err(|err| {
                error!(%err,"S3 checksum multipart initiation failed");
                api_error(StatusCode::BAD_GATEWAY, "创建分片上传失败")
            })?
            .upload_id
            .ok_or_else(|| api_error(StatusCode::BAD_GATEWAY, "缺少分片上传 ID"))
    }

    pub async fn head_matches(
        &self,
        key: &str,
        size: u64,
        mime: &str,
        checksum: &str,
    ) -> ApiResult<bool> {
        let head = self
            .require_client("S3 未配置")?
            .head_object()
            .bucket(self.bucket()?)
            .key(key)
            .checksum_mode(ChecksumMode::Enabled)
            .send()
            .await
            .map_err(|err| {
                if err
                    .raw_response()
                    .is_some_and(|res| res.status().as_u16() == 404)
                {
                    return crate::error::missing();
                }
                error!(%err, "checksum HEAD failed");
                api_error(StatusCode::BAD_GATEWAY, "无法校验对象元数据")
            })?;
        Ok(head.content_length() == Some(size as i64)
            && head.content_type() == Some(mime)
            && head.checksum_sha256() == Some(checksum))
    }
}
