use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use tracing::warn;

const BATCH_SIZE: usize = 512;
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub direct: u64,
    pub variant: u64,
}

enum Event {
    Hit {
        key: String,
        variant: bool,
    },
    Read {
        key: Option<String>,
        reply: oneshot::Sender<rusqlite::Result<Counts>>,
    },
}

pub struct AccessStats {
    sender: SyncSender<Event>,
    dropped: AtomicU64,
}

impl AccessStats {
    pub fn open(path: &str, catalog: Option<&str>) -> anyhow::Result<Self> {
        if let Some(dir) = Path::new(path)
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
        {
            std::fs::create_dir_all(dir)?;
        }
        let mut db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS image_access (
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
        let catalog = catalog.filter(|path| *path != ":memory:");
        if let Some(path) = catalog {
            db.execute("ATTACH DATABASE ? AS catalog", [path])?;
        }
        let prune = catalog.is_some();
        let (sender, receiver) = mpsc::sync_channel(8192);
        // The worker owns the connection. Closing all senders drains the queue on shutdown.
        tokio::task::spawn_blocking(move || run(&mut db, receiver, prune));
        Ok(Self {
            sender,
            dropped: AtomicU64::new(0),
        })
    }

    pub fn record(&self, key: String, variant: bool) {
        if self.sender.try_send(Event::Hit { key, variant }).is_err() {
            let dropped = self.dropped.fetch_add(1, Ordering::Relaxed) + 1;
            if dropped.is_power_of_two() {
                warn!(dropped, "access statistics queue unavailable");
            }
        }
    }

    pub async fn read(&self, key: Option<String>) -> anyhow::Result<Counts> {
        let (reply, result) = oneshot::channel();
        self.sender
            .try_send(Event::Read { key, reply })
            .map_err(|_| anyhow::anyhow!("access statistics queue unavailable"))?;
        Ok(result.await??)
    }
}

fn run(db: &mut Connection, receiver: Receiver<Event>, prune: bool) {
    let mut next_cleanup = Instant::now();
    let mut pending: HashMap<String, Counts> = HashMap::new();
    let mut hits = 0;
    let mut deadline = Instant::now() + FLUSH_INTERVAL;
    loop {
        // Run only after catalog recovery. Late hits racing a removal and
        // rows from previous releases are reconciled without per-hit lookups.
        if prune && Instant::now() >= next_cleanup {
            if let Err(error) = db.execute(
                "DELETE FROM image_access WHERE NOT EXISTS(
                    SELECT 1 FROM catalog.media WHERE id=image_access.key
                 )",
                [],
            ) {
                warn!(%error, "access statistics cleanup failed");
            }
            next_cleanup = Instant::now() + Duration::from_secs(86400);
        }
        let event = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        let mut read = None;
        let mut closing = false;
        match event {
            Ok(Event::Hit { key, variant }) => {
                let counts = pending.entry(key).or_default();
                if variant {
                    counts.variant += 1;
                } else {
                    counts.direct += 1;
                }
                hits += 1;
                if hits < BATCH_SIZE && Instant::now() < deadline {
                    continue;
                }
            }
            Ok(Event::Read { key, reply }) => read = Some((key, reply)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => closing = true,
        }
        let result = flush(db, &pending);
        if let Err(error) = &result {
            warn!(%error, hits, "dropped access statistics batch");
        }
        pending.clear();
        hits = 0;
        deadline = Instant::now() + FLUSH_INTERVAL;
        if let Some((key, reply)) = read {
            let _ = reply.send(result.and_then(|_| query(db, key.as_deref())));
        }
        if closing {
            break;
        }
    }
}

fn flush(db: &mut Connection, pending: &HashMap<String, Counts>) -> rusqlite::Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let transaction = db.transaction()?;
    {
        let mut statement = transaction.prepare_cached(
            "INSERT INTO image_access (key, direct, variant) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET direct=direct+excluded.direct, variant=variant+excluded.variant"
        )?;
        let mut total = Counts::default();
        for (key, counts) in pending {
            statement.execute(params![key, counts.direct, counts.variant])?;
            total.direct += counts.direct;
            total.variant += counts.variant;
        }
        transaction
            .prepare_cached("UPDATE access_total SET direct=direct+?,variant=variant+? WHERE id=1")?
            .execute(params![total.direct, total.variant])?;
    }
    transaction.commit()
}

fn query(db: &Connection, key: Option<&str>) -> rusqlite::Result<Counts> {
    let read = |row: &rusqlite::Row<'_>| {
        Ok(Counts {
            direct: row.get(0)?,
            variant: row.get(1)?,
        })
    };
    match key {
        Some(key) => Ok(db
            .prepare_cached("SELECT direct,variant FROM image_access WHERE key=?")?
            .query_row([key], read)
            .optional()?
            .unwrap_or_default()),
        None => db
            .prepare_cached("SELECT direct,variant FROM access_total WHERE id=1")?
            .query_row([], read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batches_are_additive_durable_and_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        let stats = AccessStats::open(path.to_str().unwrap(), None).unwrap();
        let key = "first";
        for _ in 0..600 {
            stats.record(key.into(), false);
        }
        stats.record(key.into(), true);
        stats.record("second".into(), true);
        stats.record("third".into(), false);
        stats.record("public.png".into(), true);
        let counts = stats.read(Some(key.into())).await.unwrap();
        assert_eq!(
            counts,
            Counts {
                direct: 600,
                variant: 1
            }
        );
        assert_eq!(
            stats.read(Some("missing".into())).await.unwrap(),
            Counts::default()
        );
        assert_eq!(
            stats.read(None).await.unwrap(),
            Counts {
                direct: 601,
                variant: 3
            }
        );
        drop(stats);
        let db = Connection::open(path).unwrap();
        assert_eq!(query(&db, Some(key)).unwrap(), counts);
    }

    #[tokio::test]
    async fn orphan_counts_roll_up_once_and_survive_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = dir.path().join("catalog.sqlite");
        let path = dir.path().join("stats.sqlite");
        Connection::open(&catalog)
            .unwrap()
            .execute_batch(
                "CREATE TABLE media(id TEXT PRIMARY KEY); INSERT INTO media VALUES('live');",
            )
            .unwrap();
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE image_access(key TEXT PRIMARY KEY, direct INTEGER, variant INTEGER);
             INSERT INTO image_access VALUES('live',3,1),('deleted',2,4);",
            )
            .unwrap();
        for i in 0..2 {
            let stats = AccessStats::open(path.to_str().unwrap(), catalog.to_str()).unwrap();
            stats.record("live".into(), false);
            assert_eq!(
                stats.read(None).await.unwrap(),
                Counts {
                    direct: 6 + i,
                    variant: 5
                }
            );
            assert_eq!(stats.read(Some("live".into())).await.unwrap().direct, 4 + i);
            assert_eq!(
                stats.read(Some("deleted".into())).await.unwrap(),
                Counts::default()
            );
        }
    }
}
