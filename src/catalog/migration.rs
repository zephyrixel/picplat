//! One-time conversion and recovery. No request handler ever infers a name from a key.
use super::CatalogStore;
use crate::{
    format,
    model::{digest, Blob, Kind, Media, Metadata, ModerationStatus},
    storage::Storage,
    transcode::TranscodeQueue,
};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

const INITIALIZED: &str = "_media/.initialized";

fn has_table(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )
}

fn has_column(db: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |r| r.get(0),
    )
}

fn stage_legacy(db: &Connection) -> Result<()> {
    if has_column(db, "media", "key")? {
        // Uploads from the pre-manifest format cannot be resumed.
        db.execute_batch(
            "ALTER TABLE media RENAME TO legacy_media;
             DROP TABLE IF EXISTS multipart_sessions;",
        )?;
    }
    // A v1 process may already have staged the media rows without a bucket.
    if has_table(db, "legacy_media")? {
        if has_column(db, "media_tags", "media_key")? {
            db.execute_batch("ALTER TABLE media_tags RENAME TO legacy_media_tags;")?;
        }
        if has_table(db, "tags")? && !has_column(db, "media_tags", "media_id")? {
            db.execute_batch("ALTER TABLE tags RENAME TO legacy_tags;")?;
        }
        // RENAME TABLE keeps the name of the legacy index, including when
        // an older build has already staged the tables.
        db.execute_batch("DROP INDEX IF EXISTS media_tags_tag_idx;")?;
        if !has_column(db, "legacy_media", "moderation_status")? {
            db.execute_batch(
                "ALTER TABLE legacy_media ADD COLUMN moderation_status TEXT DEFAULT 'approved';",
            )?;
        }
    }
    Ok(())
}

const SCHEMA_VERSION: u32 = 3;

pub(super) fn upgrade(db: &mut Connection) -> Result<()> {
    let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    anyhow::ensure!(
        version <= SCHEMA_VERSION,
        "unsupported catalog version {version}"
    );
    if version == SCHEMA_VERSION {
        return Ok(());
    }

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    stage_legacy(&tx)?;
    let existing = has_table(&tx, "media")?;
    if existing {
        if !has_column(&tx, "blobs", "kind")? {
            tx.execute_batch("ALTER TABLE blobs ADD COLUMN kind TEXT DEFAULT 'image';")?;
        }
        if !has_column(&tx, "blobs", "duration")? {
            tx.execute_batch("ALTER TABLE blobs ADD COLUMN duration REAL;")?;
        }
        // The intermediate v2 schema used UUIDs for tag links and did not
        // record tag order. Feed its links through the same v1 conversion.
        if version == 2 && !has_column(&tx, "media", "tags")? {
            tx.execute_batch(
                "ALTER TABLE media ADD COLUMN tags TEXT;
                 UPDATE media SET tags=(
                    SELECT json_group_array(t.name ORDER BY mt.tag_id)
                    FROM media_tags mt JOIN tags t ON t.id=mt.tag_id
                    WHERE mt.media_id=media.id);
                 DROP TABLE media_tags;
                 DROP TABLE tags;",
            )?;
        }
        tx.execute_batch(
            "ALTER TABLE reports RENAME TO old_reports;
             ALTER TABLE media RENAME TO old_media;
             ALTER TABLE blobs RENAME TO old_blobs;
             DROP INDEX IF EXISTS media_blob_idx;
             DROP INDEX IF EXISTS media_gallery_idx;
             DROP INDEX IF EXISTS reports_media_idx;
             DROP INDEX IF EXISTS multipart_created_idx;",
        )?;
    }
    tx.execute_batch(include_str!("schema.sql"))?;
    if existing {
        tx.execute_batch(include_str!("upgrade.sql"))?;
    }
    // Only v1 set user_version *after* successful bucket initialization.
    if version == 1 {
        tx.execute("INSERT INTO catalog_state VALUES('imported')", [])?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn imported(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM catalog_state WHERE name='imported')",
        [],
        |r| r.get(0),
    )
}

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

fn legacy_row(db: &Connection, key: &str) -> Result<MediaMetadata> {
    if !has_table(db, "legacy_media")? {
        return Ok(MediaMetadata::default());
    }
    let mut old = db
        .query_row(
            "SELECT filename,uploaded_at,moderation_status FROM legacy_media WHERE key=?",
            [key],
            |r| {
                Ok(MediaMetadata {
                    name: r.get(0)?,
                    created_at: r.get(1)?,
                    status: r.get(2)?,
                    tags: vec![],
                })
            },
        )
        .optional()?
        .unwrap_or_default();
    if has_table(db, "legacy_media_tags")? {
        old.tags = db
            .prepare(
                "SELECT t.name FROM legacy_media_tags mt JOIN legacy_tags t ON t.id=mt.tag_id
                                WHERE mt.media_key=? ORDER BY t.id",
            )?
            .query_map([key], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
    }
    Ok(old)
}

#[derive(Default)]
struct MediaMetadata {
    name: Option<String>,
    tags: Vec<String>,
    created_at: Option<String>,
    status: Option<String>,
}

fn s3_error((status, body): crate::error::ApiError) -> anyhow::Error {
    anyhow::anyhow!("{status} {}", body.0)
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
    let old = legacy_row(&*store.db()?, &key)?;
    let object = storage.read(&key).await.map_err(s3_error)?;
    let uploaded = object.last_modified().map(ToString::to_string);
    let filename = object.metadata().and_then(|m| m.get("filename")).cloned();
    let bytes = object.body.collect().await?.into_bytes();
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
                    key: format!("_blobs/{sha256}.bin"),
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
    if !storage.config.storage_configured() || imported(&*store.db()?)? {
        return Ok(());
    }
    let manifests = storage.list("_media/").await.map_err(s3_error)?;
    for key in &manifests {
        let Some(id) = key
            .strip_prefix("_media/")
            .and_then(|k| k.strip_suffix(".json"))
        else {
            continue;
        };
        // On a resumed rebuild avoid re-downloading manifests already committed.
        if store.contains(id)? {
            continue;
        }
        let object = storage.read(key).await.map_err(s3_error)?;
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
            item.manifest_key() == *key && item.blob.key.starts_with("_blobs/"),
            "invalid manifest {key}"
        );
        store.insert(&item)?;
    }
    // The bucket marker prevents old archived originals from being rediscovered
    // after a takedown followed by a full catalog rebuild.
    if !manifests.iter().any(|key| key == INITIALIZED) {
        for key in storage.list("").await.map_err(s3_error)? {
            if key.ends_with('/')
                || [
                    "_media/",
                    "_blobs/",
                    "_staging/",
                    "_index/",
                    "_thumbs/",
                    "_variants/",
                ]
                .iter()
                .any(|p| key.starts_with(p))
            {
                continue;
            }
            import_legacy(store, storage, key, queue).await?;
        }
        storage
            .put(INITIALIZED, Vec::new(), "application/octet-stream", None)
            .await
            .map_err(s3_error)?;
    }
    let mut db = store.db()?;
    let tx = db.transaction()?;
    tx.execute_batch(
        "DROP TABLE IF EXISTS media_search;
         DROP TABLE IF EXISTS legacy_media_tags;
         DROP TABLE IF EXISTS legacy_tags;
         DROP TABLE IF EXISTS legacy_media;
         DROP TABLE IF EXISTS albums;
         INSERT INTO catalog_state VALUES('imported');",
    )?;
    tx.commit()?;
    Ok(())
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
