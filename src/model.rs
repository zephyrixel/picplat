use crate::{
    format::{self, Format},
    keys,
};
use chrono::{SecondsFormat, Utc};
use image::ImageFormat;
use img_parts::{Bytes, DynImage, ImageEXIF};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Image,
    Video,
    Audio,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }
}

/// The only moderation states accepted by the catalog schema.
/// Keeping this as an enum prevents stringly-typed state from leaking into
/// request handlers while retaining the existing JSON representation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModerationStatus {
    #[default]
    Approved,
    Pending,
    Rejected,
}

impl ModerationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Pending => "pending",
            Self::Rejected => "rejected",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "approved" => Some(Self::Approved),
            "pending" => Some(Self::Pending),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blob {
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_hash: Option<String>,
    pub key: String,
    pub size: i64,
    pub content_type: String,
    #[serde(default)]
    pub kind: Kind,
    /// Duration in seconds, including any fractional part reported by ffprobe.
    pub duration: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn token_matches(token: &[u8], hash: &str) -> bool {
    use subtle::ConstantTimeEq;
    digest(token).as_bytes().ct_eq(hash.as_bytes()).into()
}

pub fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

impl Blob {
    pub fn can_transform(&self) -> bool {
        self.kind == Kind::Image && format::decoder(&self.content_type).is_some()
    }

    pub fn thumbnail_key(&self) -> String {
        match self.preview_hash.as_deref() {
            Some(hash) => keys::preview_key(&self.key, hash),
            None => keys::thumbnail_key(&self.key),
        }
    }

    pub fn can_thumbnail(&self) -> bool {
        if self.key.starts_with(keys::DIRECT_PREFIX) {
            return self.preview_hash.is_some();
        }
        matches!(self.kind, Kind::Video | Kind::Audio) || self.can_transform()
    }

    // The digest, size and key always describe the bytes that will be persisted.
    pub fn prepare(mut bytes: Bytes, format: Format) -> anyhow::Result<(Self, Bytes)> {
        let mut dimensions = None;
        if let Some(decoder) = format::decoder(&format.mime) {
            // Editing these containers preserves encoded pixels and animation frames.
            if matches!(
                decoder,
                ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
            ) {
                let mut image = DynImage::from_bytes(bytes)?
                    .ok_or_else(|| anyhow::anyhow!("invalid container"))?;
                image.set_exif(None);
                bytes = image.encoder().bytes();
            }
            let image = format::decode(&bytes, decoder, 16384, 128 * 1024 * 1024)?;
            dimensions = Some((image.width(), image.height()));
        }
        let sha256 = digest(&bytes);
        let (width, height) = dimensions.unzip();
        Ok((
            Self {
                key: keys::blob_key(&sha256, &format.extension),
                sha256,
                preview_hash: None,
                size: bytes.len() as i64,
                content_type: format.mime,
                kind: format.kind,
                duration: None,
                width,
                height,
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
    pub fn clean(mut self) -> Result<Self, &'static str> {
        self.display_name = clean_display_name(self.display_name);
        if self.display_name.is_empty() || self.display_name.len() > 1024 {
            return Err("文件名不能为空且最多 1024 字节");
        }
        clean_tags(&mut self.tags)?;
        Ok(self)
    }
}

pub fn clean_tags(tags: &mut Vec<String>) -> Result<(), &'static str> {
    if tags.len() > 32 {
        return Err("最多 32 个标签");
    }
    let mut seen = HashSet::new();
    for tag in tags.iter_mut() {
        *tag = tag.trim().to_owned();
        if tag.is_empty() || tag.chars().count() > 80 || tag.chars().any(char::is_control) {
            return Err("标签应为 1 到 80 个可见字符");
        }
    }
    tags.retain(|tag| seen.insert(tag.clone()));
    Ok(())
}

#[derive(Clone, Copy, Default, Debug, Serialize)]
pub struct Counts {
    pub like_count: i64,
    pub comment_count: i64,
}

// Internal persisted record. The HTTP representation is an explicit allowlist.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Media {
    pub id: String,
    pub blob: Blob,
    #[serde(skip)]
    pub counts: Counts,
    #[serde(flatten)]
    pub meta: Metadata,
    pub management_token_hash: Option<String>,
    pub created_at: String,
    pub moderation_status: ModerationStatus,
    pub legacy_key: Option<String>,
}

impl Media {
    pub fn new(blob: Blob, meta: Metadata) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            blob,
            counts: Counts::default(),
            meta,
            management_token_hash: None,
            created_at: timestamp(),
            moderation_status: ModerationStatus::Approved,
            legacy_key: None,
        }
    }

    pub fn manifest_key(&self) -> String {
        keys::manifest_key(&self.id)
    }

    pub fn approved(&self) -> bool {
        self.moderation_status == ModerationStatus::Approved
    }
}

#[derive(Serialize, Deserialize)]
pub struct DirectSession {
    pub blob: Blob,
    pub meta: Metadata,
    pub preview_size: u64,
    pub chunk_size: u64,
    pub checksums: Vec<String>,
    pub remote_id: Option<String>,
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
    use std::io::Cursor;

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
            let (blob, bytes) =
                Blob::prepare(input.clone(), format::sniff(&input).unwrap()).unwrap();
            assert_ne!(before, blob.sha256);
            assert_eq!(blob.sha256, digest(&bytes));
            assert_eq!(blob.size, bytes.len() as i64);
            assert_eq!(blob.width.zip(blob.height), Some((15, 9)));
            assert!(DynImage::from_bytes(bytes.clone())
                .unwrap()
                .unwrap()
                .exif()
                .is_none());
            assert_eq!(
                bytes,
                Blob::prepare(clean.clone(), format::sniff(&clean).unwrap())
                    .unwrap()
                    .1
            );
        }
        assert_eq!(
            digest(b"picplat"),
            "bf3c05ea140d755c48acde26dcfd27467686429a486d62d3b95f76d2e1a79fac"
        );
    }
}
