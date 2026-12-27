use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;
use std::{collections::HashSet, fs, path::Path, sync::Mutex};

#[derive(Clone, Debug)]
pub struct DiscoveredMedia {
    pub key: String,
    pub owner_id: Option<i64>,
    pub filename: String,
    pub uploaded_at: String,
    pub size: i64,
    pub content_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct MultipartSession {
    pub upload_id: String,
    pub key: String,
    pub owner_id: Option<i64>,
    pub filename: String,
    pub content_type: String,
    pub size: i64,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CatalogMedia {
    pub key: String,
    pub filename: String,
    pub uploaded_at: String,
    pub size: i64,
    pub content_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub album_id: Option<i64>,
    pub album: Option<String>,
    pub folder: Option<String>,
    pub tags: Vec<String>,
    pub moderation_status: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LibraryCatalog {
    pub albums: Vec<Album>,
    pub tags: Vec<Tag>,
    pub folders: Vec<String>,
}

pub struct CatalogStore {
    connection: Mutex<Connection>,
}

impl CatalogStore {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        if path != ":memory:" {
            if let Some(parent) = Path::new(path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)?;
            }
        }
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS albums (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                owner_id INTEGER,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                UNIQUE(owner_id, name)
             );
             CREATE UNIQUE INDEX IF NOT EXISTS albums_scope_name_idx
                ON albums(COALESCE(owner_id, 0), name);
             CREATE TABLE IF NOT EXISTS tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                owner_id INTEGER,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                UNIQUE(owner_id, name)
             );
             CREATE UNIQUE INDEX IF NOT EXISTS tags_scope_name_idx
                ON tags(COALESCE(owner_id, 0), name);
             CREATE TABLE IF NOT EXISTS media (
                key TEXT PRIMARY KEY,
                owner_id INTEGER,
                filename TEXT NOT NULL,
                uploaded_at TEXT NOT NULL,
                size INTEGER NOT NULL,
                content_type TEXT NOT NULL,
                width INTEGER,
                height INTEGER,
                album_id INTEGER REFERENCES albums(id) ON DELETE SET NULL,
                folder TEXT NOT NULL DEFAULT '',
                moderation_status TEXT NOT NULL DEFAULT 'approved'
             );
             CREATE INDEX IF NOT EXISTS media_owner_uploaded_idx
                ON media(owner_id, uploaded_at, key);
             CREATE INDEX IF NOT EXISTS media_owner_folder_idx
                ON media(owner_id, folder);
             CREATE TABLE IF NOT EXISTS media_tags (
                media_key TEXT NOT NULL REFERENCES media(key) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                PRIMARY KEY(media_key, tag_id)
             );
             CREATE INDEX IF NOT EXISTS media_tags_tag_idx ON media_tags(tag_id);
             CREATE VIRTUAL TABLE IF NOT EXISTS media_search USING fts5(
                key UNINDEXED,
                owner_id UNINDEXED,
                filename,
                album,
                tags,
                folder
             );
             CREATE TABLE IF NOT EXISTS multipart_sessions (
                upload_id TEXT PRIMARY KEY,
                key TEXT NOT NULL,
                owner_id INTEGER,
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size INTEGER NOT NULL,
                sha256 TEXT,
                created_at TEXT NOT NULL
             );",
        )?;
        let _ = connection.execute(
            "ALTER TABLE media ADD COLUMN moderation_status TEXT NOT NULL DEFAULT 'approved'",
            [],
        );
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn reconcile(
        &self,
        owner_id: Option<i64>,
        discovered: &[DiscoveredMedia],
    ) -> anyhow::Result<()> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        let keys: HashSet<&str> = discovered.iter().map(|item| item.key.as_str()).collect();
        for item in discovered {
            let indexed: bool = transaction
                .query_row(
                    "SELECT 1 FROM media_search WHERE key=?1",
                    params![item.key],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .is_some();
            transaction.execute(
                "INSERT INTO media (key,owner_id,filename,uploaded_at,size,content_type,width,height,folder)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'')
                 ON CONFLICT(key) DO UPDATE SET owner_id=excluded.owner_id,
                   uploaded_at=excluded.uploaded_at,size=excluded.size,content_type=excluded.content_type,
                   width=COALESCE(excluded.width,media.width),height=COALESCE(excluded.height,media.height)",
                params![item.key, item.owner_id, item.filename, item.uploaded_at, item.size, item.content_type,
                    item.width.map(i64::from), item.height.map(i64::from)],
            )?;
            if !indexed {
                reindex_key(&transaction, &item.key)?;
            }
        }
        let existing: Vec<String> = {
            let mut statement =
                transaction.prepare("SELECT key FROM media WHERE (?1 IS NULL OR owner_id=?1)")?;
            let rows = statement
                .query_map(params![owner_id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for key in existing {
            if !keys.contains(key.as_str()) {
                transaction.execute("DELETE FROM media_search WHERE key=?1", params![key])?;
                transaction.execute("DELETE FROM media WHERE key=?1", params![key])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn upsert_uploaded(&self, item: &DiscoveredMedia) -> anyhow::Result<()> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "INSERT INTO media (key,owner_id,filename,uploaded_at,size,content_type,width,height,folder)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'')
             ON CONFLICT(key) DO UPDATE SET owner_id=excluded.owner_id,uploaded_at=excluded.uploaded_at,
               size=excluded.size,content_type=excluded.content_type,width=excluded.width,height=excluded.height",
            params![item.key, item.owner_id, item.filename, item.uploaded_at, item.size, item.content_type,
                item.width.map(i64::from), item.height.map(i64::from)],
        )?;
        reindex_key(&transaction, &item.key)?;
        transaction.commit()?;
        Ok(())
    }

    pub fn set_moderation_status(&self, key: &str, status: &str) -> anyhow::Result<bool> {
        if !matches!(status, "approved" | "rejected" | "pending") {
            anyhow::bail!("无效的审核状态");
        }
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let changed = connection.execute(
            "UPDATE media SET moderation_status=?1 WHERE key=?2",
            params![status, key],
        )?;
        Ok(changed > 0)
    }

    pub fn create_multipart_session(&self, session: &MultipartSession) -> anyhow::Result<()> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection.execute(
            "INSERT OR REPLACE INTO multipart_sessions(upload_id,key,owner_id,filename,content_type,size,sha256,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,datetime('now'))",
            params![session.upload_id, session.key, session.owner_id, session.filename, session.content_type, session.size, session.sha256],
        )?;
        Ok(())
    }

    pub fn multipart_session(&self, upload_id: &str) -> anyhow::Result<Option<MultipartSession>> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection.query_row(
            "SELECT upload_id,key,owner_id,filename,content_type,size,sha256 FROM multipart_sessions WHERE upload_id=?1",
            params![upload_id],
            |row| Ok(MultipartSession {
                upload_id: row.get(0)?, key: row.get(1)?, owner_id: row.get(2)?, filename: row.get(3)?,
                content_type: row.get(4)?, size: row.get(5)?, sha256: row.get(6)?,
            }),
        ).optional().map_err(Into::into)
    }

    pub fn delete_multipart_session(&self, upload_id: &str) -> anyhow::Result<()> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection.execute(
            "DELETE FROM multipart_sessions WHERE upload_id=?1",
            params![upload_id],
        )?;
        Ok(())
    }

    pub fn moderation_status(&self, key: &str) -> anyhow::Result<Option<String>> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection
            .query_row(
                "SELECT moderation_status FROM media WHERE key=?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_media(
        &self,
        owner_id: Option<i64>,
        query: Option<&str>,
        album_id: Option<i64>,
        tag: Option<&str>,
        folder: Option<&str>,
    ) -> anyhow::Result<Vec<CatalogMedia>> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let sql = "SELECT m.key,m.filename,m.uploaded_at,m.size,m.content_type,m.width,m.height,
                    m.album_id,a.name,m.folder,GROUP_CONCAT(t.name,char(31)),m.moderation_status
             FROM media m LEFT JOIN albums a ON a.id=m.album_id
             LEFT JOIN media_tags mt ON mt.media_key=m.key LEFT JOIN tags t ON t.id=mt.tag_id
             WHERE (?1 IS NULL OR m.owner_id=?1)
               AND (m.moderation_status='approved' OR ?1 IS NOT NULL)
               AND (?2 IS NULL OR m.album_id=?2)
               AND (?3 IS NULL OR m.folder=?3)
               AND (?4 IS NULL OR EXISTS (SELECT 1 FROM media_tags mt2 JOIN tags t2 ON t2.id=mt2.tag_id WHERE mt2.media_key=m.key AND t2.name=?4))
               AND (?5 IS NULL OR m.key IN (SELECT key FROM media_search WHERE media_search MATCH ?5))
             GROUP BY m.key ORDER BY m.uploaded_at DESC,m.key DESC";
        let mut statement = connection.prepare(&sql)?;
        let fts = query.map(fts_query);
        let params = params![owner_id, album_id, folder, tag, fts];
        let rows = statement
            .query_map(params, |row| {
                let key: String = row.get(0)?;
                let tags = row
                    .get::<_, Option<String>>(10)?
                    .map(|value| value.split('\x1f').map(str::to_owned).collect())
                    .unwrap_or_default();
                let folder: String = row.get(9)?;
                Ok(CatalogMedia {
                    key,
                    filename: row.get(1)?,
                    uploaded_at: row.get(2)?,
                    size: row.get(3)?,
                    content_type: row.get(4)?,
                    width: row
                        .get::<_, Option<i64>>(5)?
                        .and_then(|v| u32::try_from(v).ok()),
                    height: row
                        .get::<_, Option<i64>>(6)?
                        .and_then(|v| u32::try_from(v).ok()),
                    album_id: row.get(7)?,
                    album: row.get(8)?,
                    folder: (!folder.is_empty()).then_some(folder),
                    tags,
                    moderation_status: row
                        .get::<_, Option<String>>(11)?
                        .unwrap_or_else(|| "approved".into()),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn library(&self, owner_id: Option<i64>) -> anyhow::Result<LibraryCatalog> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let mut albums = Vec::new();
        let mut statement = connection.prepare(
            "SELECT a.id,a.name,COUNT(m.key) FROM albums a LEFT JOIN media m ON m.album_id=a.id
             WHERE (?1 IS NULL OR a.owner_id=?1) GROUP BY a.id ORDER BY a.name COLLATE NOCASE",
        )?;
        for row in statement.query_map(params![owner_id], |row| {
            Ok(Album {
                id: row.get(0)?,
                name: row.get(1)?,
                count: row.get(2)?,
            })
        })? {
            albums.push(row?);
        }
        let mut tags = Vec::new();
        let mut statement = connection.prepare(
            "SELECT t.id,t.name,COUNT(mt.media_key) FROM tags t LEFT JOIN media_tags mt ON mt.tag_id=t.id
             WHERE (?1 IS NULL OR t.owner_id=?1) GROUP BY t.id ORDER BY t.name COLLATE NOCASE",
        )?;
        for row in statement.query_map(params![owner_id], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                count: row.get(2)?,
            })
        })? {
            tags.push(row?);
        }
        let mut statement = connection.prepare("SELECT DISTINCT folder FROM media WHERE (?1 IS NULL OR owner_id=?1) AND folder <> '' ORDER BY folder COLLATE NOCASE")?;
        let folders = statement
            .query_map(params![owner_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(LibraryCatalog {
            albums,
            tags,
            folders,
        })
    }

    pub fn create_album(&self, owner_id: Option<i64>, name: &str) -> anyhow::Result<Album> {
        let name = clean_name(name)?;
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection.execute(
            "INSERT INTO albums(owner_id,name,created_at) VALUES(?1,?2,datetime('now'))",
            params![owner_id, name],
        )?;
        Ok(Album {
            id: connection.last_insert_rowid(),
            name,
            count: 0,
        })
    }

    pub fn delete_album(&self, owner_id: Option<i64>, id: i64) -> anyhow::Result<bool> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        let keys: Vec<String> = transaction
            .prepare("SELECT key FROM media WHERE album_id=?1 AND (?2 IS NULL OR owner_id=?2)")?
            .query_map(params![id, owner_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let deleted = transaction.execute(
            "DELETE FROM albums WHERE id=?1 AND (?2 IS NULL OR owner_id=?2)",
            params![id, owner_id],
        )?;
        for key in keys {
            reindex_key(&transaction, &key)?;
        }
        transaction.commit()?;
        Ok(deleted > 0)
    }

    pub fn create_tag(&self, owner_id: Option<i64>, name: &str) -> anyhow::Result<Tag> {
        let name = clean_name(name)?;
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        connection.execute(
            "INSERT INTO tags(owner_id,name,created_at) VALUES(?1,?2,datetime('now'))",
            params![owner_id, name],
        )?;
        Ok(Tag {
            id: connection.last_insert_rowid(),
            name,
            count: 0,
        })
    }

    pub fn delete_tag(&self, owner_id: Option<i64>, id: i64) -> anyhow::Result<bool> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        let keys: Vec<String> = transaction.prepare("SELECT media_key FROM media_tags mt JOIN tags t ON t.id=mt.tag_id WHERE t.id=?1 AND (?2 IS NULL OR t.owner_id=?2)")?
            .query_map(params![id, owner_id], |row| row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let deleted = transaction.execute(
            "DELETE FROM tags WHERE id=?1 AND (?2 IS NULL OR owner_id=?2)",
            params![id, owner_id],
        )?;
        for key in keys {
            reindex_key(&transaction, &key)?;
        }
        transaction.commit()?;
        Ok(deleted > 0)
    }

    pub fn organize(
        &self,
        owner_id: Option<i64>,
        keys: &[String],
        album_id: Option<i64>,
        clear_album: bool,
        folder: Option<&str>,
        tags: Option<&[String]>,
        filename: Option<&str>,
    ) -> anyhow::Result<usize> {
        if keys.is_empty() || keys.len() > 1000 {
            anyhow::bail!("keys 不能为空且最多 1000 项");
        }
        if album_id.is_some() && clear_album {
            anyhow::bail!("album_id 和 clear_album 不能同时使用");
        }
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        for key in keys {
            let exists: Option<i64> = transaction
                .query_row(
                    "SELECT 1 FROM media WHERE key=?1 AND (?2 IS NULL OR owner_id=?2)",
                    params![key, owner_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                anyhow::bail!("图片不存在或不属于当前账户");
            }
        }
        if let Some(id) = album_id {
            let exists: Option<i64> = transaction
                .query_row(
                    "SELECT 1 FROM albums WHERE id=?1 AND (?2 IS NULL OR owner_id=?2)",
                    params![id, owner_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                anyhow::bail!("相册不存在或不属于当前账户");
            }
        }
        let clean_folder = folder.map(clean_folder).transpose()?;
        let clean_filename = filename.map(clean_filename).transpose()?;
        for key in keys {
            if album_id.is_some() || clear_album {
                transaction.execute(
                    "UPDATE media SET album_id=?1 WHERE key=?2",
                    params![album_id, key],
                )?;
            }
            if let Some(folder) = &clean_folder {
                transaction.execute(
                    "UPDATE media SET folder=?1 WHERE key=?2",
                    params![folder, key],
                )?;
            }
            if let Some(filename) = &clean_filename {
                if keys.len() != 1 {
                    anyhow::bail!("批量改名只支持单张图片");
                }
                transaction.execute(
                    "UPDATE media SET filename=?1 WHERE key=?2",
                    params![filename, key],
                )?;
            }
            if let Some(names) = tags {
                transaction.execute("DELETE FROM media_tags WHERE media_key=?1", params![key])?;
                for name in names {
                    let name = clean_name(name)?;
                    transaction.execute("INSERT OR IGNORE INTO tags(owner_id,name,created_at) VALUES(?1,?2,datetime('now'))", params![owner_id, name])?;
                    let id: i64 = transaction.query_row(
                        "SELECT id FROM tags WHERE ((?1 IS NULL AND owner_id IS NULL) OR owner_id=?1) AND name=?2",
                        params![owner_id, name],
                        |row| row.get(0),
                    )?;
                    transaction.execute(
                        "INSERT OR IGNORE INTO media_tags(media_key,tag_id) VALUES(?1,?2)",
                        params![key, id],
                    )?;
                }
            }
            reindex_key(&transaction, key)?;
        }
        transaction.commit()?;
        Ok(keys.len())
    }

    pub fn delete_media(&self, key: &str, owner_id: Option<i64>) -> anyhow::Result<bool> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow::anyhow!("catalog lock poisoned"))?;
        let transaction = connection.transaction()?;
        let deleted = transaction.execute(
            "DELETE FROM media WHERE key=?1 AND (?2 IS NULL OR owner_id=?2)",
            params![key, owner_id],
        )?;
        if deleted > 0 {
            transaction.execute("DELETE FROM media_search WHERE key=?1", params![key])?;
        }
        transaction.commit()?;
        Ok(deleted > 0)
    }
}

fn reindex_key(transaction: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    transaction.execute("DELETE FROM media_search WHERE key=?1", params![key])?;
    let row: Option<(String, i64, String, String, String, i64)> = transaction.query_row(
        "SELECT m.filename,COALESCE(m.owner_id,0),COALESCE(a.name,''),COALESCE(GROUP_CONCAT(t.name,' '),''),m.folder,m.key
         FROM media m LEFT JOIN albums a ON a.id=m.album_id LEFT JOIN media_tags mt ON mt.media_key=m.key LEFT JOIN tags t ON t.id=mt.tag_id
         WHERE m.key=?1 GROUP BY m.key",
        params![key],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, 0)),
    ).optional()?;
    if let Some((filename, owner, album, tags, folder, _)) = row {
        let key_text: String =
            transaction.query_row("SELECT key FROM media WHERE key=?1", params![key], |row| {
                row.get(0)
            })?;
        transaction.execute(
            "INSERT INTO media_search(key,owner_id,filename,album,tags,folder) VALUES(?1,?2,?3,?4,?5,?6)",
            params![key, owner.to_string(), format!("{filename} {key_text}"), album, tags, folder],
        )?;
    }
    Ok(())
}

fn fts_query(value: &str) -> String {
    value
        .split_whitespace()
        .filter(|part| !part.is_empty())
        .map(|part| format!("\"{}\"*", part.replace('"', " ")))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn clean_name(value: &str) -> anyhow::Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 80 {
        anyhow::bail!("名称不能为空且最多 80 个字符");
    }
    Ok(value.to_owned())
}

fn clean_folder(value: &str) -> anyhow::Result<String> {
    let value = value.trim().trim_matches('/');
    if value.is_empty() {
        return Ok(String::new());
    }
    if value
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
        || value.chars().count() > 160
    {
        anyhow::bail!("文件夹路径无效");
    }
    Ok(value.to_owned())
}

fn clean_filename(value: &str) -> anyhow::Result<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 120
        || value.contains('/')
        || value.contains('\\')
    {
        anyhow::bail!("文件名无效");
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> CatalogStore {
        CatalogStore::open(":memory:").unwrap()
    }
    fn image(key: &str, owner_id: Option<i64>) -> DiscoveredMedia {
        DiscoveredMedia {
            key: key.into(),
            owner_id,
            filename: key.rsplit('/').next().unwrap().into(),
            uploaded_at: "2026-12-27T00:00:00Z".into(),
            size: 10,
            content_type: "image/png".into(),
            width: Some(10),
            height: Some(10),
        }
    }

    #[test]
    fn metadata_crud_and_search_index_stay_in_sync() {
        let store = store();
        store.reconcile(None, &[image("a.png", None)]).unwrap();
        let album = store.create_album(None, "旅行").unwrap();
        store
            .organize(
                None,
                &["a.png".into()],
                Some(album.id),
                false,
                Some("2026/trip"),
                Some(&["海边".into()]),
                Some("sunset.png"),
            )
            .unwrap();
        let rows = store
            .list_media(None, Some("sunset"), None, None, None)
            .unwrap();
        assert_eq!(rows[0].filename, "sunset.png");
        assert_eq!(rows[0].tags, vec!["海边"]);
        assert_eq!(
            store
                .list_media(None, Some("旅行"), None, None, None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_media(None, None, None, Some("海边"), None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_media(None, None, None, None, Some("2026/trip"))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.library(None).unwrap().albums[0].count, 1);
        store.delete_album(None, album.id).unwrap();
        assert!(store
            .list_media(None, Some("旅行"), None, None, None)
            .unwrap()
            .is_empty());
        assert_eq!(
            store
                .list_media(None, None, None, None, None)
                .unwrap()
                .len(),
            1
        );
        assert!(store.delete_media("a.png", None).unwrap());
        assert!(store
            .list_media(None, None, None, None, None)
            .unwrap()
            .is_empty());
        assert!(store
            .list_media(None, Some("sunset"), None, None, None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn owner_scopes_are_isolated() {
        let store = store();
        store
            .reconcile(Some(1), &[image("users/1/a.png", Some(1))])
            .unwrap();
        store
            .reconcile(Some(2), &[image("users/2/b.png", Some(2))])
            .unwrap();
        assert_eq!(
            store
                .list_media(Some(1), None, None, None, None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_media(Some(2), None, None, None, None)
                .unwrap()
                .len(),
            1
        );
        assert!(store.create_album(Some(1), "私人").is_ok());
        assert!(store.library(Some(2)).unwrap().albums.is_empty());
    }
}
