//! Canonical object-store key construction.
//!
//! Keeping these names in one module prevents request handlers and persistence
//! code from silently developing incompatible S3 layouts.

use sha2::Digest;

pub const MEDIA_PREFIX: &str = "_media/";
pub const INITIALIZED: &str = "_media/.initialized";
pub const BLOB_PREFIX: &str = "_blobs/";
pub const DIRECT_PREFIX: &str = "blobs/";

pub fn direct_key(hash: &str) -> String {
    format!("{DIRECT_PREFIX}{hash}")
}

pub fn is_blob(key: &str) -> bool {
    key.starts_with(BLOB_PREFIX) || key.starts_with(DIRECT_PREFIX)
}

const STAGING_PREFIX: &str = "_staging/";
const INDEX_PREFIX: &str = "_index/";
const THUMBNAIL_PREFIX: &str = "_thumbs/";
const VARIANT_PREFIX: &str = "_variants/";

pub fn blob_key(digest: &str, extension: &str) -> String {
    format!("{BLOB_PREFIX}{digest}.{extension}")
}

pub fn manifest_key(id: &str) -> String {
    format!("{MEDIA_PREFIX}{id}.json")
}

pub fn manifest_id(key: &str) -> Option<&str> {
    key.strip_prefix(MEDIA_PREFIX)?.strip_suffix(".json")
}

pub fn is_legacy_object(key: &str) -> bool {
    !key.ends_with('/')
        && ![
            MEDIA_PREFIX,
            BLOB_PREFIX,
            DIRECT_PREFIX,
            STAGING_PREFIX,
            INDEX_PREFIX,
            THUMBNAIL_PREFIX,
            VARIANT_PREFIX,
        ]
        .iter()
        .any(|p| key.starts_with(p))
}

pub fn staging_key(id: &str) -> String {
    format!("{STAGING_PREFIX}{id}")
}

pub fn preview_prefix(key: &str) -> String {
    format!("{THUMBNAIL_PREFIX}{key}/")
}

pub fn preview_key(key: &str, hash: &str) -> String {
    format!("{}{hash}.webp", preview_prefix(key))
}

pub fn thumbnail_key(key: &str) -> String {
    format!("{THUMBNAIL_PREFIX}{key}.webp")
}

pub fn legacy_thumbnail_source(key: &str) -> Option<&str> {
    key.strip_prefix(THUMBNAIL_PREFIX)?.strip_suffix(".webp")
}

pub fn variant_prefix(key: &str) -> String {
    format!(
        "{VARIANT_PREFIX}{:x}/",
        sha2::Sha256::digest(key.as_bytes())
    )
}

pub fn variant_key(
    key: &str,
    width: Option<u32>,
    height: Option<u32>,
    quality: u8,
    extension: &str,
) -> String {
    format!(
        "{}{}x{}-q{quality}.{extension}",
        variant_prefix(key),
        width.unwrap_or(0),
        height.unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_never_become_legacy_uploads() {
        let blob = blob_key("abc", "png");
        assert_eq!(blob, "_blobs/abc.png");
        let thumbnail = thumbnail_key(&blob);
        assert_eq!(thumbnail, "_thumbs/_blobs/abc.png.webp");
        assert_eq!(legacy_thumbnail_source(&thumbnail), Some(blob.as_str()));
        assert_eq!(manifest_id(&manifest_key("media-id")), Some("media-id"));
        assert_eq!(manifest_id(INITIALIZED), None);
        let variant = variant_key(&blob, Some(200), None, 75, "jpg");
        assert_eq!(variant, format!("{}200x0-q75.jpg", variant_prefix(&blob)));
        for key in [
            &blob,
            &thumbnail,
            &variant,
            &staging_key("session"),
            &manifest_key("id"),
        ] {
            assert!(!is_legacy_object(key));
        }
        for key in ["_index/sha256/hash", INITIALIZED, "folder/"] {
            assert!(!is_legacy_object(key));
        }
        assert!(is_legacy_object("users/3/_media/old.jpg"));
    }
}
