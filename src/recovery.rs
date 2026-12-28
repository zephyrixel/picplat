//! One-time conversion and recovery. No request handler ever infers a name from a key.

use crate::{
    catalog::CatalogStore,
    format, keys,
    model::{digest, Blob, Kind, Media, Metadata, ModerationStatus},
    storage::{s3_error, LegacyObject, Storage},
    transcode::TranscodeQueue,
};
use anyhow::Result;
use uuid::Uuid;

fn legacy_name(key: &str, saved: Option<String>, metadata: Option<String>) -> String {
    let basename = key.rsplit('/').next().unwrap_or(key);
    if let Some(name) = saved
        .filter(|n| !n.is_empty() && n != basename)
        .or(metadata)
    {
        return name;
    }
    // Exactly one old UUID- prefix. Do not strip a UUID from a user rename.
    if let Some((prefix, name)) = basename.split_at_checked(36) {
        if let Some(rest) = name.strip_prefix('-') {
            if Uuid::try_parse(prefix).is_ok() && !rest.is_empty() {
                return rest.to_owned();
            }
        }
    }
    basename.to_owned()
}

async fn import_legacy(
    store: &CatalogStore,
    storage: &Storage,
    key: String,
    queue: &TranscodeQueue,
) -> Result<()> {
    if store.legacy(&key)?.is_some() {
        return Ok(());
    }
    let old = store.legacy_metadata(&key)?;
    let LegacyObject {
        bytes,
        filename,
        uploaded,
    } = storage.load_legacy(&key).await?;
    let (blob, bytes) = match format::sniff(&bytes)
        .filter(|f| f.kind == Kind::Image)
        .and_then(|f| Blob::prepare(bytes.clone(), f).ok())
    {
        Some(pair) => pair,
        // Old installations could store arbitrary attachments. Keep such links
        // working as downloads, never serve them as active inline content.
        None => {
            let sha256 = digest(&bytes);
            (
                Blob {
                    preview_hash: None,
                    key: keys::blob_key(&sha256, "bin"),
                    sha256,
                    size: bytes.len() as i64,
                    content_type: "application/octet-stream".into(),
                    kind: Kind::Image,
                    duration: None,
                    width: None,
                    height: None,
                },
                bytes,
            )
        }
    };
    let mut name = crate::model::clean_display_name(legacy_name(&key, old.name, filename));
    if name.is_empty() {
        name = "image".into();
    }
    let mut item = Media::new(
        blob,
        Metadata {
            display_name: name,
            tags: old.tags,
            ..Default::default()
        },
    );
    item.legacy_key = Some(key);
    if let Some(created_at) = old.created_at.or(uploaded) {
        item.created_at = created_at;
    }
    if let Some(status) = old.status {
        item.moderation_status =
            ModerationStatus::parse(&status).unwrap_or(ModerationStatus::Pending);
    }
    let new_blob = store.blob(&item.blob.sha256)?.is_none();
    if new_blob {
        storage
            .save_blob(&item.blob, bytes)
            .await
            .map_err(s3_error)?;
    }
    storage.save_manifest(&item).await.map_err(s3_error)?;
    store.insert(&item)?;
    if new_blob {
        queue.enqueue_thumbnail(&item.blob)?;
    }
    Ok(())
}

pub async fn run(store: &CatalogStore, storage: &Storage, queue: &TranscodeQueue) -> Result<()> {
    if !storage.configured() || store.imported()? {
        return Ok(());
    }
    let manifests = storage.list(keys::MEDIA_PREFIX).await.map_err(s3_error)?;
    for key in &manifests {
        let Some(id) = keys::manifest_id(key) else {
            continue;
        };
        // On a resumed rebuild avoid re-downloading manifests already committed.
        if store.contains(id)? {
            continue;
        }
        let item = storage.load_manifest(key).await?;
        store.insert(&item)?;
    }
    // The bucket marker prevents old archived originals from being rediscovered
    // after a takedown followed by a full catalog rebuild.
    if !manifests.iter().any(|key| key == keys::INITIALIZED) {
        for key in storage.list("").await.map_err(s3_error)? {
            if keys::is_legacy_object(&key) {
                import_legacy(store, storage, key, queue).await?;
            }
        }
        storage
            .put(keys::INITIALIZED, Vec::new(), "application/octet-stream")
            .await
            .map_err(s3_error)?;
    }
    store.finish_import()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_names_are_converted_only_once() {
        let id = Uuid::new_v4();
        let key = format!("users/1/2026/12/27/{id}-{id}-你好.png");
        assert_eq!(legacy_name(&key, None, None), format!("{id}-你好.png"));
        assert_eq!(
            legacy_name(&key, Some("夏 · 海.png".into()), None),
            "夏 · 海.png"
        );
        assert_eq!(legacy_name("2026/a-b.png", None, None), "a-b.png");
    }
}
