use crate::catalog::{AccessCounts, AccessStore, CatalogStore};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use tracing::warn;

const BATCH_SIZE: usize = 512;
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

enum Event {
    Hit {
        key: String,
        variant: bool,
    },
    Read {
        key: Option<String>,
        reply: oneshot::Sender<anyhow::Result<AccessCounts>>,
    },
}

pub struct AccessStats {
    sender: SyncSender<Event>,
    dropped: AtomicU64,
}

impl AccessStats {
    pub fn start(store: AccessStore, catalog: Option<Arc<CatalogStore>>) -> Self {
        let (sender, receiver) = mpsc::sync_channel(8192);
        // Closing all senders drains the queue before the worker exits.
        tokio::task::spawn_blocking(move || run(store, catalog, receiver));
        Self {
            sender,
            dropped: AtomicU64::new(0),
        }
    }

    pub fn record(&self, key: String, variant: bool) {
        if self.sender.try_send(Event::Hit { key, variant }).is_err() {
            let dropped = self.dropped.fetch_add(1, Ordering::Relaxed) + 1;
            if dropped.is_power_of_two() {
                warn!(dropped, "access statistics queue unavailable");
            }
        }
    }

    pub async fn read(&self, key: Option<String>) -> anyhow::Result<AccessCounts> {
        let (reply, result) = oneshot::channel();
        self.sender
            .try_send(Event::Read { key, reply })
            .map_err(|_| anyhow::anyhow!("access statistics queue unavailable"))?;
        result.await?
    }
}

fn run(mut store: AccessStore, catalog: Option<Arc<CatalogStore>>, receiver: Receiver<Event>) {
    let mut next_cleanup = Instant::now();
    let mut pending: HashMap<String, AccessCounts> = HashMap::new();
    let mut hits = 0;
    let mut deadline = Instant::now() + FLUSH_INTERVAL;
    loop {
        if let Some(catalog) = catalog.as_ref().filter(|_| Instant::now() >= next_cleanup) {
            if let Err(error) = store.prune(catalog) {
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
        let result = store.record_batch(&pending);
        if let Err(error) = &result {
            warn!(%error, hits, "dropped access statistics batch");
        }
        pending.clear();
        hits = 0;
        deadline = Instant::now() + FLUSH_INTERVAL;
        if let Some((key, reply)) = read {
            let _ = reply.send(result.and_then(|_| store.counts(key.as_deref())));
        }
        if closing {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batches_are_additive_durable_and_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stats.sqlite");
        let path = file.to_str().unwrap();
        let stats = AccessStats::start(AccessStore::open(path).unwrap(), None);
        for _ in 0..600 {
            stats.record("first".into(), false);
        }
        stats.record("first".into(), true);
        stats.record("second".into(), true);
        stats.record("third".into(), false);
        stats.record("public.png".into(), true);
        let first = stats.read(Some("first".into())).await.unwrap();
        assert_eq!(
            first,
            AccessCounts {
                direct: 600,
                variant: 1
            }
        );
        assert_eq!(
            stats.read(Some("missing".into())).await.unwrap(),
            AccessCounts::default()
        );
        assert_eq!(
            stats.read(None).await.unwrap(),
            AccessCounts {
                direct: 601,
                variant: 3
            }
        );
        drop(stats);
        let reopened = AccessStore::open(path).unwrap();
        assert_eq!(reopened.counts(Some("first")).unwrap(), first);
    }
}
