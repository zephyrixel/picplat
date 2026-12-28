pub mod migration;
mod search;
pub use search::Search;

use crate::model::{Blob, Kind, Media, Metadata, MultipartSession, Visibility};
use keyed_lock::r#async::KeyedLock;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard},
};

pub struct CatalogStore {
    connection: Mutex<Connection>,
    // Coordinate writes across SQLite and S3 without holding a DB transaction
    // across an await. Unrelated blobs and upload sessions remain independent.
    pub writes: KeyedLock<String>,
}

const SELECT_MEDIA: &str = "
 SELECT m.id,m.display_name,m.visibility,m.tags,m.management_token_hash,m.created_at,
        m.moderation_status,m.legacy_key,b.*
 FROM media m JOIN blobs b ON b.sha256=m.blob_id";

fn media_row(row: &Row<'_>) -> rusqlite::Result<Media> {
    let tags = serde_json::from_str(&row.get::<_, String>(3)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Media {
        id: row.get(0)?,
        meta: Metadata {
            display_name: row.get(1)?,
            visibility: if row.get::<_, String>(2)? == "public" {
                Visibility::Public
            } else {
                Visibility::Unlisted
            },
            tags,
        },
        management_token_hash: row.get(4)?,
        created_at: row.get(5)?,
        moderation_status: row.get(6)?,
        legacy_key: row.get(7)?,
        blob: blob_row(row)?,
    })
}

fn blob_row(row: &Row<'_>) -> rusqlite::Result<Blob> {
    Ok(Blob {
        sha256: row.get("sha256")?,
        key: row.get("storage_key")?,
        size: row.get("size")?,
        content_type: row.get("content_type")?,
        width: row.get("width")?,
        height: row.get("height")?,
        kind: match row.get::<_, String>("kind")?.as_str() {
            "video" => Kind::Video,
            "audio" => Kind::Audio,
            _ => Kind::Image,
        },
        duration: row.get("duration")?,
    })
}

impl CatalogStore {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        if let Some(parent) = Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let mut db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
        )?;
        let tx = db.transaction()?;
        migration::stage_legacy(&tx)?;
        tx.execute_batch("
            CREATE TABLE IF NOT EXISTS blobs (
                sha256 TEXT PRIMARY KEY,
                storage_key TEXT NOT NULL UNIQUE,
                size INTEGER NOT NULL,
                content_type TEXT NOT NULL,
                width INTEGER, height INTEGER
            );
            CREATE TABLE IF NOT EXISTS media (
                id TEXT PRIMARY KEY,
                blob_id TEXT NOT NULL REFERENCES blobs(sha256),
                display_name TEXT NOT NULL,
                visibility TEXT NOT NULL DEFAULT 'unlisted' CHECK(visibility IN ('public','unlisted')),
                management_token_hash TEXT,
                tags TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tags)),
                created_at TEXT NOT NULL,
                moderation_status TEXT NOT NULL DEFAULT 'approved' CHECK(moderation_status IN ('approved','pending','rejected')),
                legacy_key TEXT UNIQUE
            );
            CREATE INDEX IF NOT EXISTS media_blob ON media(blob_id);
            CREATE INDEX IF NOT EXISTS public_gallery ON media(created_at, id)
                WHERE visibility='public' AND moderation_status='approved';
            CREATE TABLE IF NOT EXISTS reports (
                id INTEGER PRIMARY KEY, media_id TEXT NOT NULL,
                reason TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS multipart_sessions (
                id TEXT PRIMARY KEY, session TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );")?;
        if !tx
            .prepare("SELECT * FROM blobs")?
            .column_names()
            .contains(&"kind")
        {
            tx.execute_batch(
                "
                ALTER TABLE blobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'image'
                    CHECK(kind IN ('image', 'video', 'audio'));
                ALTER TABLE blobs ADD COLUMN duration REAL;
            ",
            )?;
        }
        tx.commit()?;
        Ok(Self {
            connection: Mutex::new(db),
            writes: KeyedLock::new(),
        })
    }

    fn db(&self) -> anyhow::Result<MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))
    }

    pub fn blob(&self, digest: &str) -> anyhow::Result<Option<Blob>> {
        Ok(self
            .db()?
            .query_row(
                "SELECT b.* FROM blobs b JOIN media ON media.blob_id=b.sha256 WHERE b.sha256=? LIMIT 1",
                [digest],
                blob_row,
            )
            .optional()?)
    }

    pub fn source(&self, key: &str) -> anyhow::Result<Option<Blob>> {
        Ok(self
            .db()?
            .query_row(
                "SELECT b.* FROM blobs b JOIN media ON media.blob_id=b.sha256 WHERE b.storage_key=? LIMIT 1",
                [key],
                blob_row,
            )
            .optional()?)
    }

    pub fn insert(&self, item: &Media) -> anyhow::Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let b = &item.blob;
        tx.execute(
            "INSERT INTO blobs(sha256,storage_key,size,content_type,width,height,kind,duration)
                    VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(sha256) DO NOTHING",
            params![
                b.sha256,
                b.key,
                b.size,
                b.content_type,
                b.width,
                b.height,
                b.kind.as_str(),
                b.duration
            ],
        )?;
        tx.execute(
            "INSERT INTO media(id,blob_id,display_name,visibility,management_token_hash,
                               tags,created_at,moderation_status,legacy_key)
             VALUES(?,?,?,?,?,?,?,?,?)",
            params![
                item.id,
                b.sha256,
                item.meta.display_name,
                item.meta.visibility.as_str(),
                item.management_token_hash,
                serde_json::to_string(&item.meta.tags)?,
                item.created_at,
                item.moderation_status,
                item.legacy_key
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn update(&self, item: &Media) -> anyhow::Result<()> {
        let changed = self.db()?.execute(
            "UPDATE media SET display_name=?,visibility=?,tags=?,moderation_status=? WHERE id=?",
            params![
                item.meta.display_name,
                item.meta.visibility.as_str(),
                serde_json::to_string(&item.meta.tags)?,
                item.moderation_status,
                item.id
            ],
        )?;
        anyhow::ensure!(changed == 1, "media missing");
        Ok(())
    }

    pub fn get(&self, id: &str) -> anyhow::Result<Option<Media>> {
        Ok(self
            .db()?
            .query_row(&format!("{SELECT_MEDIA} WHERE m.id=?"), [id], media_row)
            .optional()?)
    }

    pub fn legacy(&self, key: &str) -> anyhow::Result<Option<Media>> {
        Ok(self
            .db()?
            .query_row(
                &format!("{SELECT_MEDIA} WHERE m.legacy_key=?"),
                [key],
                media_row,
            )
            .optional()?)
    }

    // Count actual references in the same transaction as removal. Keep a
    // zero-reference row until S3 confirms cleanup, so a restart can retry.
    pub fn remove(&self, item: &Media) -> anyhow::Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        tx.execute("DELETE FROM media WHERE id=?", [&item.id])?;
        let last = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM media WHERE blob_id=?)",
            [&item.blob.sha256],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(last)
    }

    pub fn unused_blobs(&self) -> anyhow::Result<Vec<String>> {
        let keys = self.db()?.prepare(
            "SELECT storage_key FROM blobs WHERE NOT EXISTS(SELECT 1 FROM media WHERE blob_id=blobs.sha256)")?
            .query_map([], |row|row.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(keys)
    }

    pub fn forget_blob(&self, key: &str) -> anyhow::Result<()> {
        self.db()?
            .execute("DELETE FROM blobs WHERE storage_key=?", [key])?;
        Ok(())
    }

    pub fn report(&self, id: &str, reason: &str) -> anyhow::Result<bool> {
        Ok(self.db()?.execute(
            "INSERT INTO reports(media_id,reason) SELECT id,? FROM media WHERE id=? AND moderation_status='approved'",
            params![reason,id])? == 1)
    }

    pub fn add_session(&self, id: &str, session: &MultipartSession) -> anyhow::Result<()> {
        self.db()?.execute(
            "INSERT INTO multipart_sessions(id,session) VALUES(?,?)",
            params![id, serde_json::to_string(session)?],
        )?;
        Ok(())
    }

    pub fn session(&self, id: &str) -> anyhow::Result<Option<MultipartSession>> {
        let data: Option<String> = self
            .db()?
            .query_row(
                "SELECT session FROM multipart_sessions WHERE id=?",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn end_session(&self, id: &str) -> anyhow::Result<()> {
        self.db()?
            .execute("DELETE FROM multipart_sessions WHERE id=?", [id])?;
        Ok(())
    }
}
