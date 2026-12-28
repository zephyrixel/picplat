use crate::error::{api_error, ApiResult};
use axum::{body::Bytes, http::StatusCode};
use chrono::{SecondsFormat, Utc};
use image::{ImageFormat, ImageReader};
use img_parts::{DynImage, ImageEXIF};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, io::Cursor};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    #[default]
    Unlisted,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Unlisted => "unlisted",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blob {
    pub sha256: String,
    pub key: String,
    pub size: i64,
    pub content_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Blob {
    // Only these bytes may be persisted or used for deduplication. Container
    // editing preserves the encoded image data, including animation frames.
    pub fn prepare(bytes: Bytes) -> anyhow::Result<(Self, Bytes)> {
        let format = image::guess_format(&bytes)?;
        let ext = match format {
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Png => "png",
            ImageFormat::Gif => "gif",
            ImageFormat::WebP => "webp",
            _ => anyhow::bail!("unsupported image format"),
        };
        let bytes = if format == ImageFormat::Gif {
            bytes
        } else {
            let mut image =
                DynImage::from_bytes(bytes)?.ok_or_else(|| anyhow::anyhow!("invalid container"))?;
            image.set_exif(None);
            image.encoder().bytes()
        };
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        reader.limits(limits);
        let image = reader.decode()?;
        let sha256 = digest(&bytes);
        Ok((
            Self {
                key: format!("_blobs/{sha256}.{ext}"),
                sha256,
                size: bytes.len() as i64,
                content_type: format.to_mime_type().into(),
                width: Some(image.width()),
                height: Some(image.height()),
            },
            bytes,
        ))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Metadata {
    #[serde(alias = "filename")]
    pub display_name: String,
    #[serde(default)]
    pub visibility: Visibility,
    #[serde(default)]
    pub tags: Vec<String>,
}

pub fn clean_display_name(mut name: String) -> String {
    name.retain(|c| !c.is_control() && c != '/' && c != '\\');
    name
}

impl Metadata {
    pub fn clean(mut self) -> ApiResult<Self> {
        self.display_name = clean_display_name(self.display_name);
        if self.display_name.is_empty() || self.display_name.len() > 1024 {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                "文件名不能为空且最多 1024 字节",
            ));
        }
        if self.tags.len() > 32 {
            return Err(api_error(StatusCode::BAD_REQUEST, "最多 32 个标签"));
        }
        let mut seen = HashSet::new();
        for tag in &mut self.tags {
            *tag = tag.trim().to_owned();
            if tag.is_empty() || tag.chars().count() > 80 || tag.chars().any(char::is_control) {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "标签应为 1 到 80 个可见字符",
                ));
            }
        }
        self.tags.retain(|tag| seen.insert(tag.clone()));
        Ok(self)
    }
}

// Internal persisted record. The HTTP representation is an explicit allowlist.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Media {
    pub id: String,
    pub blob: Blob,
    #[serde(flatten)]
    pub meta: Metadata,
    pub management_token_hash: Option<String>,
    pub created_at: String,
    pub moderation_status: String,
    pub legacy_key: Option<String>,
}

impl Media {
    pub fn new(blob: Blob, meta: Metadata) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            blob,
            meta,
            management_token_hash: None,
            created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true),
            moderation_status: "approved".into(),
            legacy_key: None,
        }
    }

    pub fn manifest_key(&self) -> String {
        format!("_media/{}.json", self.id)
    }

    pub fn approved(&self) -> bool {
        self.moderation_status == "approved"
    }
}

#[derive(Serialize, Deserialize)]
pub struct MultipartSession {
    pub key: String,
    pub remote_id: String,
    pub meta: Metadata,
    pub size: u64,
    pub chunk_size: usize,
    pub sha256: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::DynamicImage;

    #[test]
    fn unicode_names_are_never_inferred_or_truncated() {
        let name = format!(" {}-日落🌄 e\u{301} (2).png ", Uuid::new_v4());
        let meta = Metadata {
            display_name: format!("\\{name}\r/\n"),
            tags: vec![" 云 ".into(), "云".into()],
            ..Default::default()
        }
        .clean()
        .unwrap();
        assert_eq!(meta.display_name, name);
        assert_eq!(meta.tags, ["云"]);
        assert_eq!(meta.visibility, Visibility::Unlisted);
        assert!(Metadata {
            display_name: "/\r".into(),
            ..Default::default()
        }
        .clean()
        .is_err());
    }

    #[test]
    fn stripping_exif_precedes_hashing_and_preserves_image_data() {
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
            let mut buf = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(15, 9)
                .write_to(&mut buf, format)
                .unwrap();
            let clean: Bytes = buf.into_inner().into();
            let mut container = DynImage::from_bytes(clean.clone()).unwrap().unwrap();
            container.set_exif(Some(Bytes::from_static(b"II\x2a\0private GPS data")));
            let input = container.encoder().bytes();
            let before = digest(&input);
            let (blob, bytes) = Blob::prepare(input).unwrap();
            assert_ne!(before, blob.sha256);
            assert_eq!(blob.sha256, digest(&bytes));
            assert_eq!(blob.size, bytes.len() as i64);
            assert_eq!(blob.width.zip(blob.height), Some((15, 9)));
            assert!(DynImage::from_bytes(bytes.clone())
                .unwrap()
                .unwrap()
                .exif()
                .is_none());
            assert_eq!(bytes, Blob::prepare(clean).unwrap().1);
        }
        assert_eq!(
            digest(b"picplat"),
            "bf3c05ea140d755c48acde26dcfd27467686429a486d62d3b95f76d2e1a79fac"
        );
    }
}
