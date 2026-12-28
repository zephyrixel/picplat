//! The only persistence boundary for the catalog, access counters and job queue.
//! Keep their existing files and write lifetimes independent. No connection,
//! transaction or SQL type leaves this module.
mod access;
mod collections;
mod direct;
mod jobs;
mod migration;
mod search;
mod social;

pub use access::{AccessCounts, AccessStore};
pub use collections::{Collection, CollectionEdit};
pub use jobs::{JobStore, TranscodeJob, TranscodeStatus};
pub use search::{Search, SearchError};
pub use social::{CommentInput, CommentQuery, Target};

use crate::model::{Blob, Kind, Media, Metadata, ModerationStatus, MultipartSession, Visibility};
use keyed_lock::r#async::KeyedLock;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row, Transaction};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{Mutex, MutexGuard},
};

/// SQLite is deliberately the source of truth for the catalog. S3 contains
/// media bytes and recovery manifests, while reports and resumable sessions
/// stay local and are pruned independently.
pub struct CatalogStore {
    connection: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    // Coordinate writes across SQLite and S3 without holding a DB transaction
    // across an await. Unrelated blobs and upload sessions remain independent.
    writes: KeyedLock<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum CommunityError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("记录不存在或不可用")]
    Missing,
    #[error("令牌无效")]
    Forbidden,
    #[error("公开集合将公开未列出资源的存在，请先确认")]
    ConfirmExposure,
}

pub struct ExpiredSession {
    pub created_at: String,
    pub id: String,
    pub session: Option<MultipartSession>,
}

/// The durable preview lifecycle. `preview_hash` remains the ready marker for
/// the generated object, while this state records a missing or terminal result
/// without consulting the auxiliary queue database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PreviewState {
    #[default]
    Missing,
    Pending,
    Ready,
    Failed,
}

impl PreviewState {
    fn parse(value: &str) -> rusqlite::Result<Self> {
        match value {
            "missing" => Ok(Self::Missing),
            "pending" => Ok(Self::Pending),
            "ready" => Ok(Self::Ready),
            "failed" => Ok(Self::Failed),
            other => Err(enum_error(0, other, "preview_state")),
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CatalogReport {
    pub id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_body: Option<String>,
    pub reason: String,
    pub created_at: String,
}

fn enum_error(index: usize, value: &str, expected: &'static str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        index,
        rusqlite::types::Type::Text,
        format!("invalid {expected}: {value}").into(),
    )
}

fn counts_row(row: &Row<'_>) -> rusqlite::Result<crate::model::Counts> {
    Ok(crate::model::Counts {
        like_count: row.get("like_count")?,
        comment_count: row.get("comment_count")?,
    })
}

fn tags_row(row: &Row<'_>, index: usize) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(row.get_ref(index)?.as_str()?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn visibility_row(row: &Row<'_>, index: usize) -> rusqlite::Result<Visibility> {
    Ok(match row.get_ref(index)?.as_str()? {
        "public" => Visibility::Public,
        "unlisted" => Visibility::Unlisted,
        other => return Err(enum_error(index, other, "visibility")),
    })
}

fn media_row(row: &Row<'_>) -> rusqlite::Result<Media> {
    let tags = tags_row(row, 3)?;
    let visibility = visibility_row(row, 2)?;
    let moderation = row.get_ref(6)?.as_str()?;
    let moderation_status = ModerationStatus::parse(moderation)
        .ok_or_else(|| enum_error(6, moderation, "moderation_status"))?;
    Ok(Media {
        id: row.get(0)?,
        meta: Metadata {
            display_name: row.get(1)?,
            visibility,
            tags,
        },
        management_token_hash: row.get(4)?,
        created_at: row.get(5)?,
        moderation_status,
        legacy_key: row.get(7)?,
        blob: blob_row(row, 8)?,
        counts: counts_row(row)?,
    })
}

// blob_details is returned alone or after the eight media columns.
fn blob_row(row: &Row<'_>, base: usize) -> rusqlite::Result<Blob> {
    let kind = match row.get_ref(base + 6)?.as_str()? {
        "video" => Kind::Video,
        "audio" => Kind::Audio,
        "image" => Kind::Image,
        other => return Err(enum_error(base + 6, other, "kind")),
    };
    Ok(Blob {
        sha256: row.get(base)?,
        preview_hash: row.get("preview_hash")?,
        key: row.get(base + 1)?,
        size: row.get(base + 2)?,
        content_type: row.get(base + 3)?,
        width: row.get(base + 4)?,
        height: row.get(base + 5)?,
        kind,
        duration: row.get(base + 7)?,
    })
}

// Bind the entire tag list once per statement. No round trip per tag.
fn index_media(tx: &Transaction<'_>, seq: i64, tags: &[String]) -> anyhow::Result<()> {
    if !tags.is_empty() {
        let json = serde_json::to_string(tags)?;
        tx.prepare_cached(
            "INSERT INTO tags(name) SELECT value FROM json_each(?) WHERE true
             ON CONFLICT(name) DO NOTHING",
        )?
        .execute([&json])?;
        tx.prepare_cached(
            "INSERT INTO media_tags(media_id,tag_id,position)
             SELECT ?1,t.id,j.key FROM json_each(?2) j JOIN tags t ON t.name=j.value
             WHERE true ON CONFLICT(tag_id,media_id) DO NOTHING",
        )?
        .execute(params![seq, json])?;
    }
    tx.prepare_cached(
        "INSERT INTO gallery_search(rowid,text) SELECT seq,text FROM gallery_documents WHERE seq=?",
    )?
    .execute([seq])?;
    Ok(())
}

const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn configure(db: &Connection) -> rusqlite::Result<()> {
    db.set_prepared_statement_cache_capacity(64);
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         PRAGMA temp_store=MEMORY;
         PRAGMA cache_size=-20000;
         PRAGMA mmap_size=268435456;",
    )
}

fn open_connection(path: &str) -> anyhow::Result<Connection> {
    if let Some(parent) = Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let db = Connection::open(path)?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    Ok(db)
}

fn open_auxiliary(path: &str) -> anyhow::Result<Connection> {
    let db = open_connection(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    Ok(db)
}

impl CatalogStore {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        let mut db = open_connection(path)?;
        configure(&db)?;
        // On a new file set auto_vacuum before WAL initializes the header.
        db.execute_batch(
            "PRAGMA auto_vacuum=INCREMENTAL;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;",
        )?;
        migration::upgrade(&mut db)?;
        // Existing NONE databases need one rewrite to add pointer maps.
        // Check independently of user_version so an interrupted VACUUM retries.
        if db.pragma_query_value(None, "auto_vacuum", |r| r.get::<_, u32>(0))? == 0 {
            db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;")?;
        }

        let mut readers = Vec::new();
        if db.path().is_some_and(|p| !p.is_empty()) {
            let count = std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 4))
                .unwrap_or(1);
            for _ in 0..count {
                let reader = Connection::open_with_flags(
                    path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
                )?;
                reader.busy_timeout(BUSY_TIMEOUT)?;
                configure(&reader)?;
                readers.push(Mutex::new(reader));
            }
        }
        Ok(Self {
            connection: Mutex::new(db),
            readers,
            writes: KeyedLock::new(),
        })
    }

    pub async fn lock_write(&self, key: String) -> impl Drop + '_ {
        // Old server uploads and direct uploads of the same content share
        // the lock even when their physical keys use different layouts.
        let lock = key
            .strip_prefix(crate::keys::BLOB_PREFIX)
            .and_then(|tail| tail.split_once('.'))
            .map(|(hash, _)| crate::keys::direct_key(hash))
            .unwrap_or(key);
        self.writes.lock(lock).await
    }

    fn db(&self) -> anyhow::Result<MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))
    }

    fn read(&self) -> anyhow::Result<MutexGuard<'_, Connection>> {
        // Only a private in-memory database needs to share the writer.
        let Some(first) = self.readers.first() else {
            return self.db();
        };
        if let Some(db) = self.readers.iter().find_map(|r| r.try_lock().ok()) {
            return Ok(db);
        }
        first
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog reader lock poisoned"))
    }

    pub fn maintain(&self) -> anyhow::Result<()> {
        let db = self.db()?;
        // incremental_vacuum yields one row per freed page. execute_batch
        // stops after the first SQLITE_ROW, so explicitly drive it to DONE.
        let mut statement = db.prepare("PRAGMA incremental_vacuum(256)")?;
        let mut pages = statement.query([])?;
        while pages.next()?.is_some() {}
        db.execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(PASSIVE);")?;
        Ok(())
    }

    pub fn blob(&self, digest: &str) -> anyhow::Result<Option<Blob>> {
        Ok(self
            .read()?
            .prepare_cached(
                "SELECT b.* FROM blob_details b
                 WHERE b.seq=(SELECT seq FROM blobs WHERE sha256=unhex(?))
                   AND EXISTS(SELECT 1 FROM media m WHERE m.blob_id=b.seq)",
            )?
            .query_row([digest], |r| blob_row(r, 0))
            .optional()?)
    }

    pub fn source(&self, key: &str) -> anyhow::Result<Option<Blob>> {
        Ok(self
            .read()?
            .prepare_cached(
                "SELECT b.* FROM blob_details b WHERE b.storage_key=?
                 AND EXISTS(SELECT 1 FROM media m WHERE m.blob_id=b.seq)",
            )?
            .query_row([key], |r| blob_row(r, 0))
            .optional()?)
    }

    pub fn preview_state(&self, key: &str) -> anyhow::Result<PreviewState> {
        let value = self
            .read()?
            .prepare_cached("SELECT preview_state FROM blobs WHERE storage_key=?")?
            .query_row([key], |row| row.get::<_, String>(0))
            .optional()?;
        Ok(value
            .map(|value| PreviewState::parse(&value))
            .transpose()?
            .unwrap_or_default())
    }

    pub fn preview_states_for(
        &self,
        keys: &[&str],
    ) -> anyhow::Result<HashMap<String, PreviewState>> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        self.read()?
            .prepare_cached(
                "SELECT b.storage_key,b.preview_state
                 FROM blobs b JOIN json_each(?) j ON j.value=b.storage_key",
            )?
            .query_map([serde_json::to_string(keys)?], |row| {
                Ok((row.get(0)?, PreviewState::parse(row.get_ref(1)?.as_str()?)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(Into::into)
    }

    /// Atomically claim the first lazy request for this Blob.
    pub fn mark_preview_pending(&self, key: &str) -> anyhow::Result<bool> {
        Ok(self.db()?.execute(
            "UPDATE blobs SET preview_state='pending'
             WHERE storage_key=? AND preview_hash IS NULL AND preview_state='missing'",
            [key],
        )? == 1)
    }

    pub fn mark_preview_missing(&self, key: &str) -> anyhow::Result<()> {
        self.db()?.execute(
            "UPDATE blobs SET preview_state='missing'
             WHERE storage_key=? AND preview_hash IS NULL AND preview_state='pending'",
            [key],
        )?;
        Ok(())
    }

    pub fn mark_preview_ready(&self, key: &str, hash: &str) -> anyhow::Result<bool> {
        Ok(self.db()?.execute(
            "UPDATE blobs SET preview_hash=?,preview_state='ready'
             WHERE storage_key=? AND preview_hash IS NULL
               AND preview_state IN ('missing','pending')",
            params![hash, key],
        )? == 1)
    }

    pub fn mark_preview_failed(&self, key: &str) -> anyhow::Result<()> {
        self.db()?.execute(
            "UPDATE blobs SET preview_state='failed'
             WHERE storage_key=? AND preview_hash IS NULL AND preview_state IN ('missing','pending')",
            [key],
        )?;
        Ok(())
    }

    pub fn insert(&self, item: &Media) -> anyhow::Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let b = &item.blob;
        tx.prepare_cached(
            "INSERT INTO blobs(sha256,storage_key,size,content_type,width,height,kind,duration,preview_hash,preview_state)
             VALUES(unhex(?),?,?,?,?,?,?,?, ?,CASE WHEN ? IS NULL THEN 'missing' ELSE 'ready' END)
             ON CONFLICT(sha256) DO NOTHING",
        )?
        .execute(params![
            b.sha256,
            b.key,
            b.size,
            b.content_type,
            b.width,
            b.height,
            b.kind.as_str(),
            b.duration,
            b.preview_hash,
            b.preview_hash
        ])?;
        let seq = tx
            .prepare_cached(
                "INSERT INTO media(id,blob_id,display_name,visibility,management_token_hash,
                                   created_at,moderation_status,legacy_key)
                 VALUES(?1,(SELECT seq FROM blobs WHERE sha256=unhex(?2)),?3,?4,
                        coalesce(unhex(?5),?5),?6,?7,?8)",
            )?
            .insert(params![
                item.id,
                b.sha256,
                item.meta.display_name,
                item.meta.visibility.as_str(),
                item.management_token_hash,
                item.created_at,
                item.moderation_status.as_str(),
                item.legacy_key
            ])?;
        index_media(&tx, seq, &item.meta.tags)?;
        tx.commit()?;
        Ok(())
    }

    pub fn update(&self, item: &Media) -> anyhow::Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let seq: i64 = tx.query_row(
            "UPDATE media SET display_name=?,visibility=?,moderation_status=? WHERE id=? RETURNING seq",
            params![
                item.meta.display_name,
                item.meta.visibility.as_str(),
                item.moderation_status.as_str(),
                item.id
            ],
            |r| r.get(0),
        )?;
        tx.execute("DELETE FROM gallery_search WHERE rowid=?", [seq])?;
        tx.execute("DELETE FROM media_tags WHERE media_id=?", [seq])?;
        index_media(&tx, seq, &item.meta.tags)?;
        tx.commit()?;
        Ok(())
    }

    pub fn contains(&self, id: &str) -> anyhow::Result<bool> {
        Ok(self
            .read()?
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM media WHERE id=?)")?
            .query_row([id], |r| r.get(0))?)
    }

    pub fn get(&self, id: &str) -> anyhow::Result<Option<Media>> {
        Ok(self
            .read()?
            .prepare_cached("SELECT * FROM media_details WHERE id=?")?
            .query_row([id], media_row)
            .optional()?)
    }

    pub fn legacy(&self, key: &str) -> anyhow::Result<Option<Media>> {
        Ok(self
            .read()?
            .prepare_cached("SELECT * FROM media_details WHERE legacy_key=?")?
            .query_row([key], media_row)
            .optional()?)
    }

    // Count actual references in the same transaction as removal. Keep a
    // zero-reference row until S3 confirms cleanup, so a restart can retry.
    pub fn remove(&self, item: &Media) -> anyhow::Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let blob_id: i64 = tx.query_row(
            "DELETE FROM media WHERE id=? RETURNING blob_id",
            [&item.id],
            |r| r.get(0),
        )?;
        let last = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM media WHERE blob_id=?)",
            [blob_id],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(last)
    }

    pub fn unused_blobs(&self) -> anyhow::Result<Vec<String>> {
        let keys = self
            .read()?
            .prepare(
                "SELECT storage_key FROM blobs b
                 WHERE NOT EXISTS(SELECT 1 FROM media m WHERE m.blob_id=b.seq)",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(keys)
    }

    pub fn forget_blob(&self, key: &str) -> anyhow::Result<()> {
        self.db()?
            .execute("DELETE FROM blobs WHERE storage_key=?", [key])?;
        Ok(())
    }

    pub fn report(&self, id: &str, reason: &str) -> anyhow::Result<bool> {
        Ok(self.db()?.execute(
            "INSERT INTO reports(media_id,reason)
             SELECT id,? FROM media WHERE id=? AND moderation_status='approved'",
            params![reason, id],
        )? == 1)
    }

    pub fn moderation_queue(
        &self,
        status: ModerationStatus,
        limit: usize,
    ) -> anyhow::Result<Vec<Media>> {
        let limit = i64::try_from(limit.clamp(1, 100)).unwrap_or(100);
        self.read()?
            .prepare_cached(
                "SELECT * FROM media_details
                 WHERE moderation_status=? ORDER BY created_at DESC,id DESC LIMIT ?",
            )?
            .query_map(params![status.as_str(), limit], media_row)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn reports(&self, limit: usize) -> anyhow::Result<Vec<CatalogReport>> {
        let limit = i64::try_from(limit.clamp(1, 100)).unwrap_or(100);
        self.read()?
            .prepare_cached(
                "SELECT r.id,r.media_id,r.reason,r.created_at,r.comment_id,c.body FROM reports r
                 LEFT JOIN comments c ON c.id=r.comment_id ORDER BY r.id DESC LIMIT ?",
            )?
            .query_map([limit], |row| {
                Ok(CatalogReport {
                    id: row.get(0)?,
                    media_id: row.get(1)?,
                    comment_id: row.get(4)?,
                    comment_body: row.get(5)?,
                    reason: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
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
            .read()?
            .prepare_cached(
                "SELECT session FROM multipart_sessions WHERE id=?
                 AND created_at >= datetime('now','-1 day')",
            )?
            .query_row([id], |r| r.get(0))
            .optional()?;
        Ok(data.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn end_session(&self, id: &str) -> anyhow::Result<()> {
        self.db()?
            .execute("DELETE FROM multipart_sessions WHERE id=?", [id])?;
        Ok(())
    }

    // Leave the recovery record in place until remote cleanup succeeds.
    pub fn expired_sessions(&self, after: (&str, &str)) -> anyhow::Result<Vec<ExpiredSession>> {
        let rows = self
            .read()?
            .prepare_cached(
                "SELECT created_at,id,session FROM multipart_sessions
                 WHERE created_at < datetime('now','-1 day') AND (created_at,id)>(?1,?2)
                 ORDER BY created_at,id LIMIT 128",
            )?
            .query_map(after, |r| {
                // Keep the cursor even if one row is unreadable. Never skip the
                // rest of the page or delete an unverified staging object.
                let session = serde_json::from_str(r.get_ref(2)?.as_str()?).ok();
                Ok(ExpiredSession {
                    created_at: r.get(0)?,
                    id: r.get(1)?,
                    session,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    // A bounded batch from the statistics store. Check only committed media
    // IDs, including unlisted and pending ones, without opening another file.
    fn missing_ids(&self, ids: &[String]) -> anyhow::Result<Vec<String>> {
        let missing = self
            .read()?
            .prepare_cached(
                "SELECT j.value FROM json_each(?) j
                 WHERE NOT EXISTS (SELECT 1 FROM media WHERE id=j.value)",
            )?
            .query_map([serde_json::to_string(ids)?], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(missing)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod community_tests;
