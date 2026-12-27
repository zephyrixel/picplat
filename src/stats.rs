use rusqlite::{params, Connection};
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
        owner: Option<i64>,
        reply: oneshot::Sender<rusqlite::Result<Counts>>,
    },
}

pub struct AccessStats {
    sender: SyncSender<Event>,
    dropped: AtomicU64,
}

impl AccessStats {
    pub fn open(path: &str) -> anyhow::Result<Self> {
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
             ) WITHOUT ROWID;",
        )?;
        let (sender, receiver) = mpsc::sync_channel(8192);
        // The worker owns the connection. Closing all senders drains the queue on shutdown.
        tokio::task::spawn_blocking(move || run(&mut db, receiver));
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

    pub async fn read(&self, key: Option<String>, owner: Option<i64>) -> anyhow::Result<Counts> {
        let (reply, result) = oneshot::channel();
        self.sender
            .try_send(Event::Read { key, owner, reply })
            .map_err(|_| anyhow::anyhow!("access statistics queue unavailable"))?;
        Ok(result.await??)
    }
}

fn run(db: &mut Connection, receiver: Receiver<Event>) {
    let mut pending: HashMap<String, Counts> = HashMap::new();
    let mut hits = 0;
    let mut deadline = Instant::now() + FLUSH_INTERVAL;
    loop {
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
            Ok(Event::Read { key, owner, reply }) => read = Some((key, owner, reply)),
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
        if let Some((key, owner, reply)) = read {
            let _ = reply.send(result.and_then(|_| query(db, key.as_deref(), owner)));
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
        for (key, counts) in pending {
            statement.execute(params![key, counts.direct, counts.variant])?;
        }
    }
    transaction.commit()
}

fn query(db: &Connection, key: Option<&str>, owner: Option<i64>) -> rusqlite::Result<Counts> {
    // GLOB is case-sensitive and can use the key index for the user's prefix.
    let scope = owner
        .map(|id| format!("users/{id}/*"))
        .unwrap_or_else(|| "*".to_owned());
    let columns = |row: &rusqlite::Row<'_>| {
        Ok(Counts {
            direct: row.get(0)?,
            variant: row.get(1)?,
        })
    };
    if let Some(key) = key {
        db.query_row(
            "SELECT COALESCE(SUM(direct),0), COALESCE(SUM(variant),0) FROM image_access WHERE key=?1 AND key GLOB ?2",
            params![key, scope], columns,
        )
    } else {
        db.query_row(
            "SELECT COALESCE(SUM(direct),0), COALESCE(SUM(variant),0) FROM image_access WHERE key GLOB ?1",
            [scope], columns,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batches_are_additive_durable_and_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        let stats = AccessStats::open(path.to_str().unwrap()).unwrap();
        let key = "users/1/a.png";
        for _ in 0..600 {
            stats.record(key.into(), false);
        }
        stats.record(key.into(), true);
        stats.record("users/1/b.png".into(), true);
        stats.record("users/10/a.png".into(), false);
        stats.record("public.png".into(), true);
        let counts = stats.read(Some(key.into()), Some(1)).await.unwrap();
        assert_eq!(
            counts,
            Counts {
                direct: 600,
                variant: 1
            }
        );
        assert_eq!(
            stats.read(Some(key.into()), Some(10)).await.unwrap(),
            Counts::default()
        );
        assert_eq!(
            stats.read(None, Some(1)).await.unwrap(),
            Counts {
                direct: 600,
                variant: 2
            }
        );
        assert_eq!(
            stats.read(None, None).await.unwrap(),
            Counts {
                direct: 601,
                variant: 3
            }
        );
        drop(stats);
        let db = Connection::open(path).unwrap();
        assert_eq!(query(&db, Some(key), None).unwrap(), counts);
    }
}
