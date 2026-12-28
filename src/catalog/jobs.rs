use super::open_auxiliary;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

pub struct JobStore {
    db: Mutex<Connection>,
}

#[derive(Debug)]
pub struct TranscodeJob {
    pub id: i64,
    pub source_key: String,
    pub attempts: u32,
    pub(crate) max_attempts: u32,
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct TranscodeStatus {
    status: String,
    attempts: u32,
}

impl TranscodeStatus {
    pub fn succeeded(&self) -> bool {
        self.status == "succeeded"
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            status: row.get(0)?,
            attempts: row.get(1)?,
        })
    }
}

impl JobStore {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        let db = open_auxiliary(path)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS transcode_jobs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_key TEXT NOT NULL,
                kind TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                attempts INTEGER NOT NULL DEFAULT 0,
                max_attempts INTEGER NOT NULL,
                last_error TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE INDEX IF NOT EXISTS transcode_source_idx ON transcode_jobs(source_key,kind,id);
             CREATE INDEX IF NOT EXISTS transcode_pending_idx ON transcode_jobs(id) WHERE status='pending';
             CREATE UNIQUE INDEX IF NOT EXISTS transcode_pending_source_idx
                ON transcode_jobs(source_key, kind) WHERE status IN ('pending','running');
             UPDATE transcode_jobs SET status='pending' WHERE status='running';",
        )?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> anyhow::Result<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| anyhow::anyhow!("job store lock poisoned"))
    }

    pub fn enqueue(&self, source_key: &str, max_attempts: u32) -> anyhow::Result<()> {
        self.insert(source_key, max_attempts, "pending")
    }

    pub fn record_ready(&self, source_key: &str, max_attempts: u32) -> anyhow::Result<()> {
        self.insert(source_key, max_attempts, "succeeded")
    }

    fn insert(&self, source_key: &str, max_attempts: u32, status: &str) -> anyhow::Result<()> {
        self.db()?
            .prepare_cached(
                "INSERT INTO transcode_jobs(source_key,kind,max_attempts,status)
                 VALUES(?1,'thumbnail',?2,?3)
                 ON CONFLICT(source_key,kind) WHERE status IN ('pending','running') DO NOTHING",
            )?
            .execute(params![source_key, max_attempts.max(1), status])?;
        Ok(())
    }

    pub fn status_for(&self, key: &str) -> anyhow::Result<Option<TranscodeStatus>> {
        Ok(self
            .db()?
            .prepare_cached(
                "SELECT status,attempts FROM transcode_jobs
                 WHERE source_key=? AND kind='thumbnail' ORDER BY id DESC LIMIT 1",
            )?
            .query_row([key], TranscodeStatus::from_row)
            .optional()?)
    }

    pub fn statuses_for(&self, keys: &[&str]) -> anyhow::Result<HashMap<String, TranscodeStatus>> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        // One indexed seek per distinct source, all in a single snapshot.
        let jobs = self
            .db()?
            .prepare_cached(
                "SELECT j.status,j.attempts,j.source_key
                 FROM (SELECT DISTINCT value AS key FROM json_each(?)) k
                 JOIN transcode_jobs j ON j.id=(
                    SELECT id FROM transcode_jobs
                    WHERE source_key=k.key AND kind='thumbnail' ORDER BY id DESC LIMIT 1
                 )",
            )?
            .query_map([serde_json::to_string(keys)?], |row| {
                Ok((row.get(2)?, TranscodeStatus::from_row(row)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(jobs)
    }

    pub fn claim(&self) -> anyhow::Result<Option<TranscodeJob>> {
        Ok(self
            .db()?
            .prepare_cached(
                "UPDATE transcode_jobs SET status='running',updated_at=datetime('now')
                 WHERE id=(SELECT id FROM transcode_jobs WHERE status='pending' ORDER BY id LIMIT 1)
                 RETURNING id,source_key,attempts,max_attempts",
            )?
            .query_row([], |row| {
                Ok(TranscodeJob {
                    id: row.get(0)?,
                    source_key: row.get(1)?,
                    attempts: row.get(2)?,
                    max_attempts: row.get(3)?,
                })
            })
            .optional()?)
    }

    pub fn finish(&self, job: &TranscodeJob, error: Option<&str>) -> anyhow::Result<()> {
        let attempts = job.attempts.saturating_add(u32::from(error.is_some()));
        let status = match error {
            None => "succeeded",
            Some(_) if attempts >= job.max_attempts => "failed",
            Some(_) => "pending",
        };
        self.db()?.prepare_cached(
            "UPDATE transcode_jobs SET status=?,attempts=?,last_error=?,updated_at=datetime('now')
             WHERE id=?",
        )?.execute(params![status, attempts, error, job.id])?;
        Ok(())
    }

    pub fn forget(&self, source_key: &str) -> anyhow::Result<()> {
        self.db()?
            .prepare_cached("DELETE FROM transcode_jobs WHERE source_key=?")?
            .execute([source_key])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claim_survives_restart_without_duplicating_work_or_resetting_attempts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("jobs/queue.sqlite");
        let path = file.to_str().unwrap();
        let store = JobStore::open(path).unwrap();
        store.enqueue("first", 3).unwrap();
        store.enqueue("first", 1).unwrap();
        let job = store.claim().unwrap().unwrap();
        store.finish(&job, Some("unavailable")).unwrap();
        let running = store.claim().unwrap().unwrap();
        assert_eq!(running.id, job.id);
        assert_eq!(running.attempts, 1);
        store.enqueue("first", 1).unwrap();
        assert!(store.claim().unwrap().is_none());
        store.enqueue("second", 0).unwrap();
        store.record_ready("cover", 3).unwrap();
        drop(store);

        let store = JobStore::open(path).unwrap();
        let resumed = store.claim().unwrap().unwrap();
        assert_eq!(resumed.id, job.id);
        assert_eq!(resumed.attempts, 1);
        assert_eq!(
            store.status_for("first").unwrap().unwrap().status,
            "running"
        );
        store.finish(&resumed, None).unwrap();
        let second = store.claim().unwrap().unwrap();
        assert_eq!(second.source_key, "second");
        store.finish(&second, Some("one attempt")).unwrap();
        assert!(store.claim().unwrap().is_none());
        drop(store);

        let store = JobStore::open(path).unwrap();
        let statuses = store
            .statuses_for(&["first", "second", "cover", "second", "absent"])
            .unwrap();
        assert_eq!(statuses.len(), 3);
        assert!(statuses["first"].succeeded());
        assert_eq!(statuses["first"].attempts, 1);
        assert!(statuses["cover"].succeeded());
        assert_eq!(statuses["second"].status, "failed");
        assert!(store.claim().unwrap().is_none());
        let count: i64 = store
            .db()
            .unwrap()
            .query_row("SELECT count(*) FROM transcode_jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
    }

    #[test]
    fn retry_budget_latest_status_and_removal_are_per_source() {
        let store = JobStore::open(":memory:").unwrap();
        store.enqueue("img", 3).unwrap();
        for (n, expected) in [(1, "pending"), (2, "pending"), (3, "failed")] {
            let job = store.claim().unwrap().unwrap();
            store.finish(&job, Some("unavailable")).unwrap();
            let status = store.status_for("img").unwrap().unwrap();
            assert_eq!(status.status, expected);
            assert_eq!(status.attempts, n);
        }
        assert!(store.claim().unwrap().is_none());
        store.enqueue("img", 1).unwrap();
        assert_eq!(
            store.statuses_for(&["img"]).unwrap()["img"].status,
            "pending"
        );
        let job = store.claim().unwrap().unwrap();
        store.forget("img").unwrap();
        store.finish(&job, None).unwrap();
        assert!(store.status_for("img").unwrap().is_none());
    }
}
