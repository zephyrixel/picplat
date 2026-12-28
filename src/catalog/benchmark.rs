//! Release-mode comparison against the previous catalog, see README.
//! This module also runs unchanged under v1 in a temporary source tree.
use super::*;
use serde_json::json;
use std::{hint::black_box, time::Instant};

fn median<T>(name: &str, trials: usize, mut query: impl FnMut() -> T) {
    for _ in 0..3 {
        black_box(query());
    }
    let mut times = Vec::new();
    for _ in 0..trials {
        let start = Instant::now();
        black_box(query());
        times.push(start.elapsed());
    }
    times.sort();
    println!(
        "{name:22} {:10.3} ms",
        times[trials / 2].as_secs_f64() * 1000.
    );
}

#[test]
#[ignore = "100k-row on-disk benchmark"]
fn catalog_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.db");
    let path = file.to_str().unwrap();
    // Both versions start with the same v1 file. The new version exercises
    // the production upgrade including the one-time VACUUM.
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(include_str!("v1.sql")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         BEGIN;
         WITH RECURSIVE series(n) AS (
           SELECT 1 UNION ALL SELECT n+1 FROM series WHERE n<100000
         )
         INSERT INTO blobs(sha256,storage_key,size,content_type,width,height)
         SELECT printf('%064x',n),printf('_blobs/%064x.png',n),
                1000+n*997%50000,'image/png',1920,1080 FROM series;
         INSERT INTO media(id,blob_id,display_name,visibility,management_token_hash,tags,created_at,moderation_status)
         SELECT printf('%08x-0000-4000-8000-%012x',rowid*4093,rowid),sha256,
                printf('Photo-%06d-%s.png',rowid,CASE WHEN rowid%4001=0 THEN 'aurora' ELSE '城市' END),
                CASE WHEN rowid%5=0 THEN 'unlisted' ELSE 'public' END,printf('%064x',rowid*4471),
                json_array(printf('tag-%04d',rowid%4096),printf('topic-%02d',rowid%50),'旅行'),
                strftime('%Y-%m-%dT%H:%M:%SZ',1700000000+rowid/4,'unixepoch'),
                CASE WHEN rowid%13=0 THEN 'pending' ELSE 'approved' END FROM blobs;
         COMMIT; VACUUM;",
    ).unwrap();
    drop(db);
    let start = Instant::now();
    let store = CatalogStore::open(path).unwrap();
    println!("open / upgrade {:?}", start.elapsed());
    let db = store.db().unwrap();
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    let n: usize = db
        .query_row(
            "SELECT count(*) FROM media WHERE visibility='public' AND moderation_status='approved'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    println!(
        "public {n}, {} bytes, sqlite {}",
        file.metadata().unwrap().len(),
        rusqlite::version()
    );
    let id: String = db
        .query_row(
            "SELECT id FROM media WHERE visibility='public' AND moderation_status='approved'
         ORDER BY created_at DESC,id DESC LIMIT 1 OFFSET 59999",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(db);
    let item = store.get(&id).unwrap().unwrap();
    println!(
        "result detail: {}",
        crate::model::digest(&serde_json::to_vec(&item).unwrap())
    );
    let deep = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&Cursor {
            search: Search::default(),
            id: id.clone(),
            created_at: item.created_at,
            rank: item.blob.size,
            collections: false,
        })
        .unwrap(),
    );
    for (name, input) in [
        ("gallery", json!({})),
        ("after 60000", json!({"cursor":deep})),
        ("largest", json!({"sort":"largest"})),
        ("q=aurora", json!({"q":"aurora"})),
        ("q=photo", json!({"q":"photo"})),
        ("q=tag-0123", json!({"q":"tag-0123"})),
        ("q=没有", json!({"q":"没有"})),
        ("tag=tag-0123", json!({"tag":"tag-0123"})),
        ("tag=旅行", json!({"tag":"旅行"})),
    ] {
        let query: Search = serde_json::from_value(input).unwrap();
        let (rows, next) = store.list(query.clone()).unwrap();
        let result = serde_json::to_vec(&(rows, next)).unwrap();
        println!("result {name}: {}", crate::model::digest(&result));
        median(name, 21, || store.list(query.clone()).unwrap());
    }
    median("detail", 1001, || store.get(&id).unwrap().unwrap());
}
