//! SQLite upgrades and import checkpoints. Bucket recovery lives in recovery.rs.
use super::CatalogStore;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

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

const SCHEMA_VERSION: u32 = 6;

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
    if version < 3 {
        upgrade_to_v3(&tx, version)?;
    }
    if version < 4 {
        tx.execute_batch(include_str!("community.sql"))?;
    }
    if version < 5 {
        tx.execute_batch(include_str!("direct.sql"))?;
    }
    if version < 6 {
        tx.execute_batch(include_str!("preview.sql"))?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn upgrade_to_v3(tx: &Connection, version: u32) -> Result<()> {
    stage_legacy(tx)?;
    let existing = has_table(tx, "media")?;
    if existing {
        if !has_column(tx, "blobs", "kind")? {
            tx.execute_batch("ALTER TABLE blobs ADD COLUMN kind TEXT DEFAULT 'image';")?;
        }
        if !has_column(tx, "blobs", "duration")? {
            tx.execute_batch("ALTER TABLE blobs ADD COLUMN duration REAL;")?;
        }
        // The intermediate v2 schema used UUIDs for tag links and did not
        // record tag order. Feed its links through the same v1 conversion.
        if version == 2 && !has_column(tx, "media", "tags")? {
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
    Ok(())
}

#[derive(Default)]
pub struct LegacyMetadata {
    pub name: Option<String>,
    pub tags: Vec<String>,
    pub created_at: Option<String>,
    pub status: Option<String>,
}

impl CatalogStore {
    pub fn imported(&self) -> Result<bool> {
        Ok(self.read()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM catalog_state WHERE name='imported')",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn legacy_metadata(&self, key: &str) -> Result<LegacyMetadata> {
        let db = self.read()?;
        if !has_table(&db, "legacy_media")? {
            return Ok(LegacyMetadata::default());
        }
        let mut old = db
            .query_row(
                "SELECT filename,uploaded_at,moderation_status FROM legacy_media WHERE key=?",
                [key],
                |r| {
                    Ok(LegacyMetadata {
                        name: r.get(0)?,
                        created_at: r.get(1)?,
                        status: r.get(2)?,
                        tags: vec![],
                    })
                },
            )
            .optional()?
            .unwrap_or_default();
        if has_table(&db, "legacy_media_tags")? {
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

    pub fn finish_import(&self) -> Result<()> {
        let mut db = self.db()?;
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
}
