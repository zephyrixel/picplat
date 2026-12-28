use super::{open_auxiliary, CatalogStore};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccessCounts {
    pub direct: u64,
    pub variant: u64,
}

/// Owned by the statistics worker. The all-time total includes removed media.
pub struct AccessStore {
    db: Connection,
}

impl AccessStore {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        let db = open_auxiliary(path)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS image_access (
                key TEXT PRIMARY KEY,
                direct INTEGER NOT NULL,
                variant INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS access_total (
                id INTEGER PRIMARY KEY CHECK(id=1),
                direct INTEGER NOT NULL,
                variant INTEGER NOT NULL
             );
             INSERT INTO access_total
             SELECT 1,(SELECT coalesce(sum(direct),0) FROM image_access),
                      (SELECT coalesce(sum(variant),0) FROM image_access)
             WHERE NOT EXISTS(SELECT 1 FROM access_total);",
        )?;
        Ok(Self { db })
    }

    pub fn record_batch(&mut self, pending: &HashMap<String, AccessCounts>) -> anyhow::Result<()> {
        if pending.is_empty() {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO image_access(key,direct,variant) VALUES(?,?,?)
                 ON CONFLICT(key) DO UPDATE SET direct=direct+excluded.direct,variant=variant+excluded.variant",
            )?;
            let mut total = AccessCounts::default();
            for (key, counts) in pending {
                statement.execute(params![key, counts.direct, counts.variant])?;
                total.direct += counts.direct;
                total.variant += counts.variant;
            }
            tx.prepare_cached(
                "UPDATE access_total SET direct=direct+?,variant=variant+? WHERE id=1",
            )?
            .execute(params![total.direct, total.variant])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn counts(&self, key: Option<&str>) -> anyhow::Result<AccessCounts> {
        let read = |row: &Row<'_>| {
            Ok(AccessCounts {
                direct: row.get(0)?,
                variant: row.get(1)?,
            })
        };
        match key {
            Some(key) => Ok(self
                .db
                .prepare_cached("SELECT direct,variant FROM image_access WHERE key=?")?
                .query_row([key], read)
                .optional()?
                .unwrap_or_default()),
            None => Ok(self
                .db
                .prepare_cached("SELECT direct,variant FROM access_total WHERE id=1")?
                .query_row([], read)?),
        }
    }

    // A removed media ID is never reused. Delete only confirmed orphans and
    // release the catalog reader between pages, even for large installations.
    pub fn prune(&self, catalog: &CatalogStore) -> anyhow::Result<()> {
        let mut page = self
            .db
            .prepare_cached("SELECT key FROM image_access WHERE key>? ORDER BY key LIMIT 512")?;
        let mut remove = self.db.prepare_cached(
            "DELETE FROM image_access WHERE key IN (SELECT value FROM json_each(?))",
        )?;
        let mut after = String::new();
        loop {
            let ids = page
                .query_map([&after], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            let Some(last) = ids.last() else {
                return Ok(());
            };
            after.clone_from(last);
            let missing = catalog.missing_ids(&ids)?;
            if !missing.is_empty() {
                remove.execute([serde_json::to_string(&missing)?])?;
            }
        }
    }
}
