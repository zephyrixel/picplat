use super::*;
use serde_json::json;

fn query(store: &CatalogStore, q: &str, tag: &str) -> Vec<Media> {
    let search = serde_json::from_value(json!({"q":q, "tag":tag})).unwrap();
    store.list(search).unwrap().0
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn seed(db: &Connection) {
    db.execute_batch(include_str!("v1.sql")).unwrap();
    db.execute_batch(
        r#"INSERT INTO blobs VALUES(lower(hex(zeroblob(32))),'_blobs/h.jpg',123,'image/jpeg',12,9,'image',NULL);
           INSERT INTO media VALUES
             ('p',lower(hex(zeroblob(32))),'Photo "OR" 🌄.jpg','public',lower(hex(zeroblob(32))),'["海岸线","A","共享"]','2026-01-01','approved','a/b'),
             ('s',lower(hex(zeroblob(32))),'Private.jpg','unlisted',NULL,'["共享","A"]','2026-01-02','approved',NULL),
             ('r',lower(hex(zeroblob(32))),'Review.jpg','public',NULL,'[]','2026-01-03','pending',NULL);
           INSERT INTO reports(media_id,reason) VALUES('p','live'),('removed','orphan');
           INSERT INTO multipart_sessions(id,session) VALUES('ongoing','{}');"#,
    ).unwrap();
}

#[test]
fn v1_upgrade_preserves_identity_order_and_shared_references() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite");
    let path = file.to_str().unwrap();
    seed(&Connection::open(path).unwrap());
    for _ in 0..2 {
        let store = CatalogStore::open(path).unwrap();
        let p = store.legacy("a/b").unwrap().unwrap();
        assert_eq!(p.id, "p");
        assert_eq!(p.management_token_hash, Some("00".repeat(32)));
        assert_eq!(p.blob.sha256, "00".repeat(32));
        assert_eq!(p.meta.tags, ["海岸线", "A", "共享"]);
        assert_eq!(
            store.preview_state(&p.blob.key).unwrap(),
            PreviewState::Missing
        );
        assert_eq!(query(&store, "海岸线", "").len(), 1);
        assert_eq!(query(&store, "photo", "共享").len(), 1);
        assert!(query(&store, "review", "").is_empty());
        assert!(query(&store, "private", "").is_empty());
        let db = store.db().unwrap();
        assert_eq!(count(&db, "PRAGMA user_version"), 6);
        assert_eq!(count(&db, "PRAGMA auto_vacuum"), 2);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM catalog_state WHERE name='imported'"
            ),
            1
        );
        assert_eq!(count(&db, "SELECT count(*) FROM reports"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM multipart_sessions"), 1);
        assert_eq!(
            count(&db, "SELECT count(*) FROM pragma_foreign_key_check"),
            0
        );
        assert_eq!(count(&db,"SELECT count(*) FROM sqlite_schema WHERE name IN ('media_blob','public_gallery','old_media')"),0);
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
    }
    let store = CatalogStore::open(path).unwrap();
    assert!(!store.remove(&store.get("p").unwrap().unwrap()).unwrap());
    assert_eq!(
        count(&store.db().unwrap(), "SELECT count(*) FROM reports"),
        0
    );
    assert_eq!(count(&store.db().unwrap(), "SELECT count(*) FROM tags"), 2);
    assert_eq!(store.get("s").unwrap().unwrap().meta.tags, ["共享", "A"]);
    assert!(query(&store, "海岸线", "").is_empty());
}

#[test]
fn preview_state_claims_once_and_persists_ready_or_terminal_failure() {
    let store = CatalogStore::open(":memory:").unwrap();
    let mut item = Media::new(
        Blob {
            preview_hash: None,
            sha256: crate::model::digest(b"lazy-preview"),
            key: "_blobs/lazy.png".into(),
            size: 12,
            content_type: "image/png".into(),
            kind: Kind::Image,
            duration: None,
            width: Some(2),
            height: Some(2),
        },
        Metadata {
            display_name: "lazy.png".into(),
            ..Default::default()
        },
    );
    item.id = "lazy".into();
    store.insert(&item).unwrap();
    assert_eq!(
        store.preview_state(&item.blob.key).unwrap(),
        PreviewState::Missing
    );
    assert!(store.mark_preview_pending(&item.blob.key).unwrap());
    assert!(!store.mark_preview_pending(&item.blob.key).unwrap());
    assert_eq!(
        store.preview_state(&item.blob.key).unwrap(),
        PreviewState::Pending
    );
    store.mark_preview_failed(&item.blob.key).unwrap();
    assert_eq!(
        store.preview_state(&item.blob.key).unwrap(),
        PreviewState::Failed
    );
    assert!(!store.mark_preview_pending(&item.blob.key).unwrap());

    let mut ready = item;
    ready.id = "ready".into();
    ready.blob.sha256 = crate::model::digest(b"ready-preview");
    ready.blob.key = "_blobs/ready.png".into();
    store.insert(&ready).unwrap();
    assert!(store.mark_preview_pending(&ready.blob.key).unwrap());
    assert!(store.mark_preview_ready(&ready.blob.key, "abc123").unwrap());
    assert_eq!(
        store.preview_state(&ready.blob.key).unwrap(),
        PreviewState::Ready
    );
    assert_eq!(
        store
            .get("ready")
            .unwrap()
            .unwrap()
            .blob
            .preview_hash
            .as_deref(),
        Some("abc123")
    );
}

#[test]
fn failed_upgrade_rolls_back_and_newer_versions_are_refused() {
    let mut db = Connection::open_in_memory().unwrap();
    seed(&db);
    db.execute("UPDATE media SET display_name='' WHERE id='p'", [])
        .unwrap();
    assert!(migration::upgrade(&mut db).is_err());
    assert_eq!(count(&db, "PRAGMA user_version"), 1);
    assert_eq!(
        count(
            &db,
            "SELECT json_array_length(tags) FROM media WHERE id='p'"
        ),
        3
    );
    assert_eq!(count(&db, "SELECT count(*) FROM reports"), 2);
    db.execute_batch("PRAGMA user_version=99;").unwrap();
    assert!(migration::upgrade(&mut db).is_err());
    assert_eq!(count(&db, "PRAGMA user_version"), 99);
}

#[test]
fn intermediate_uuid_links_and_image_only_databases_can_upgrade() {
    for version in [0, 2] {
        let mut db = Connection::open_in_memory().unwrap();
        seed(&db);
        if version == 2 {
            db.execute_batch(
                "PRAGMA user_version=2;
                 ALTER TABLE media DROP COLUMN tags;
                 CREATE TABLE tags(id INTEGER PRIMARY KEY,name TEXT UNIQUE);
                 CREATE TABLE media_tags(media_id TEXT REFERENCES media(id),tag_id INTEGER REFERENCES tags(id));
                 CREATE INDEX media_tags_tag_idx ON media_tags(tag_id,media_id);
                 INSERT INTO tags VALUES(1,'sea');
                 INSERT INTO media_tags VALUES('p',1);"
            ).unwrap();
        } else {
            db.execute_batch(
                "PRAGMA user_version=0; ALTER TABLE blobs DROP COLUMN kind;
                              ALTER TABLE blobs DROP COLUMN duration;",
            )
            .unwrap();
        }
        migration::upgrade(&mut db).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM catalog_state"), 0);
        let item = db
            .query_row("SELECT * FROM media_details WHERE id='p'", [], media_row)
            .unwrap();
        assert_eq!(item.blob.kind, Kind::Image);
        assert_eq!(
            item.meta.tags[0],
            if version == 2 { "sea" } else { "海岸线" }
        );
    }
}

#[test]
fn wal_readers_see_committed_data_and_maintenance_returns_disk_pages() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite");
    let store = CatalogStore::open(file.to_str().unwrap()).unwrap();
    assert!(!store.readers.is_empty());
    assert!(store
        .read()
        .unwrap()
        .is_readonly(rusqlite::DatabaseName::Main)
        .unwrap());
    {
        let mut db = store.db().unwrap();
        assert_eq!(count(&db, "PRAGMA auto_vacuum"), 2);
        let tx = db.transaction().unwrap();
        tx.execute(
            "INSERT INTO multipart_sessions(id,session) VALUES('x','{}')",
            [],
        )
        .unwrap();
        assert_eq!(
            count(
                &store.read().unwrap(),
                "SELECT count(*) FROM multipart_sessions"
            ),
            0
        );
        tx.commit().unwrap();
        assert_eq!(
            count(
                &store.read().unwrap(),
                "SELECT count(*) FROM multipart_sessions"
            ),
            1
        );
        db.execute_batch(
            "CREATE TABLE padding(data BLOB);
             INSERT INTO padding VALUES(zeroblob(2097152));
             DROP TABLE padding;
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
    }
    let free = || count(&store.db().unwrap(), "PRAGMA freelist_count");
    let bytes = || file.metadata().unwrap().len();
    let (before, size) = (free(), bytes());
    assert!(before > 256);
    store.maintain().unwrap();
    let page_size = count(&store.db().unwrap(), "PRAGMA page_size") as u64;
    // optimize may allocate additional pages for sqlite_stat tables.
    assert!(before - free() >= 256);
    assert_eq!(size - bytes(), 256 * page_size);
    println!(
        "incremental vacuum: {} -> {} pages free, {} -> {} bytes",
        before,
        free(),
        size,
        bytes()
    );
}

#[test]
fn search_treats_fts_syntax_literally_and_tracks_transactional_edits() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite");
    seed(&Connection::open(&file).unwrap());
    let store = CatalogStore::open(file.to_str().unwrap()).unwrap();
    let mut item = store.get("p").unwrap().unwrap();
    for term in ["PHOTO", "海", "海岸", "海岸线", "\"OR\"", "o \"", "🌄.j"] {
        assert_eq!(query(&store, term, "").len(), 1, "{term}");
    }
    for term in ["%_", "photo OR review", "海岸线\nA", "' OR 1=1 --"] {
        assert!(query(&store, term, "").is_empty());
    }
    assert!(query(&store, "", "a").is_empty());
    item.meta.tags = vec!["共享".into(), "A".into(), "New%_*".into()];
    item.meta.display_name = "after.jpg".into();
    store.update(&item).unwrap();
    assert_eq!(store.get("p").unwrap().unwrap().meta.tags, item.meta.tags);
    assert!(query(&store, "海岸线", "").is_empty());
    assert!(query(&store, "photo", "").is_empty());
    assert_eq!(query(&store, "%_*", "").len(), 1);
    item.meta.tags.push(String::new());
    assert!(store.update(&item).is_err());
    assert_eq!(query(&store, "new", "").len(), 1);
    item.meta.tags.clear();
    item.meta.visibility = Visibility::Unlisted;
    store.update(&item).unwrap();
    assert!(query(&store, "after", "").is_empty());
    item.meta.visibility = Visibility::Public;
    store.update(&item).unwrap();
    assert_eq!(query(&store, "after", "").len(), 1);
    assert!(query(&store, "new", "").is_empty());
}

#[test]
fn moderation_queue_and_reports_are_bounded_and_ordered() {
    let db = CatalogStore::open(":memory:").unwrap();
    let mut item = Media::new(
        Blob {
            preview_hash: None,
            sha256: crate::model::digest(b"moderation"),
            key: "_blobs/moderation.png".into(),
            size: 10,
            content_type: "image/png".into(),
            kind: Kind::Image,
            duration: None,
            width: Some(2),
            height: Some(2),
        },
        Metadata {
            display_name: "review.png".into(),
            visibility: Visibility::Public,
            ..Default::default()
        },
    );
    item.id = "review".into();
    item.moderation_status = ModerationStatus::Pending;
    db.insert(&item).unwrap();
    assert_eq!(
        db.moderation_queue(ModerationStatus::Pending, 0)
            .unwrap()
            .len(),
        1
    );
    assert!(db
        .moderation_queue(ModerationStatus::Approved, 10)
        .unwrap()
        .is_empty());
    assert!(!db.report("review", "spam").unwrap());
    item.moderation_status = ModerationStatus::Approved;
    db.update(&item).unwrap();
    assert!(db.report("review", "spam").unwrap());
    let reports = db.reports(0).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(
        (reports[0].media_id.as_deref(), reports[0].reason.as_str()),
        (Some("review"), "spam")
    );
}

#[test]
fn common_terms_and_rare_filters_preserve_page_boundaries_in_all_orders() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite");
    let db = Connection::open(&file).unwrap();
    db.execute_batch(include_str!("v1.sql")).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<750)
         INSERT INTO blobs(sha256,storage_key,size,content_type)
         SELECT printf('%064x',i),printf('_blobs/%d',i),i%7,'image/png' FROM n;
         INSERT INTO media(id,blob_id,display_name,tags,visibility,created_at,moderation_status)
         SELECT printf('%04d',rowid),sha256,'测试 photo.jpg',
                json_array('热门',CASE WHEN rowid%9=0 THEN 'Rare' ELSE 'other' END),
                CASE WHEN rowid%10=0 THEN 'unlisted' ELSE 'public' END,
                printf('%04d',rowid/5),CASE WHEN rowid%11=0 THEN 'pending' ELSE 'approved' END
         FROM blobs;",
    )
    .unwrap();
    drop(db);
    let store = CatalogStore::open(file.to_str().unwrap()).unwrap();
    for sort in ["newest", "oldest", "largest", "likes", "comments"] {
        for (q, tag, rare) in [
            ("", "", false),
            ("PHOTO", "热门", false),
            ("热门", "", false),
            ("rar", "热门", true),
            ("photo", "Rare", true),
        ] {
            let mut expected: Vec<_> = (1..=750)
                .filter(|i| i % 10 != 0 && i % 11 != 0 && (!rare || i % 9 == 0))
                .collect();
            match sort {
                "newest" | "likes" | "comments" => expected.reverse(),
                "largest" => expected.sort_by_key(|i| std::cmp::Reverse(i % 7)),
                _ => {}
            }
            let mut cursor = None;
            let mut ids = Vec::new();
            loop {
                let search = serde_json::from_value(json!({
                    "q":q, "tag":tag, "sort":sort, "limit":37, "cursor":cursor
                }))
                .unwrap();
                let (items, next) = store.list(search).unwrap();
                ids.extend(items.into_iter().map(|m| m.id.parse::<i32>().unwrap()));
                assert!(ids.len() <= expected.len());
                if next.is_none() {
                    break;
                }
                cursor = next;
            }
            assert_eq!(ids, expected, "{sort} {q} {tag}");
        }
    }
}

impl CatalogStore {
    pub(crate) fn expire_session(&self, id: &str) {
        let changed = self
            .db()
            .unwrap()
            .execute(
                "UPDATE multipart_sessions SET created_at=datetime('now','-2 days') WHERE id=?",
                [id],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }
}

#[test]
fn old_access_counts_roll_up_once_and_survive_paged_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.sqlite");
    seed(&Connection::open(&catalog).unwrap());
    let store = CatalogStore::open(catalog.to_str().unwrap()).unwrap();
    let file = dir.path().join("stats.sqlite");
    Connection::open(&file)
        .unwrap()
        .execute_batch(
            "CREATE TABLE image_access(key TEXT PRIMARY KEY, direct INTEGER, variant INTEGER);
         INSERT INTO image_access VALUES ('p',3,1),('s',2,4),('r',1,0);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1050)
         INSERT INTO image_access SELECT printf('gone-%04d',i),1,1 FROM n;",
        )
        .unwrap();
    for i in 0..2 {
        let mut stats = AccessStore::open(file.to_str().unwrap()).unwrap();
        stats.prune(&store).unwrap();
        stats
            .record_batch(&std::collections::HashMap::from([(
                "p".into(),
                AccessCounts {
                    direct: 1,
                    variant: 0,
                },
            )]))
            .unwrap();
        assert_eq!(
            stats.counts(None).unwrap(),
            AccessCounts {
                direct: 1057 + i,
                variant: 1055
            }
        );
        assert_eq!(stats.counts(Some("p")).unwrap().direct, 4 + i);
        assert_eq!(stats.counts(Some("s")).unwrap().variant, 4);
        assert_eq!(stats.counts(Some("r")).unwrap().direct, 1);
        assert_eq!(
            stats.counts(Some("gone-1050")).unwrap(),
            AccessCounts::default()
        );
        assert_eq!(
            count(
                &Connection::open(&file).unwrap(),
                "SELECT count(*) FROM image_access"
            ),
            3
        );
    }
    assert_eq!(count(&store.db().unwrap(), "PRAGMA user_version"), 6);
    assert_eq!(count(&store.db().unwrap(), "SELECT count(*) FROM sqlite_schema WHERE name IN ('image_access','access_total','transcode_jobs')"), 0);
}

#[test]
fn upgrading_v4_adds_direct_tickets_without_rebuilding_media() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    db.execute_batch(include_str!("community.sql")).unwrap();
    db.execute_batch("PRAGMA user_version=4;
       INSERT INTO blobs(sha256,storage_key,size,content_type) VALUES(zeroblob(32),'_blobs/example.png',12,'image/png');
       INSERT INTO media(id,blob_id,display_name,created_at,like_count) VALUES('before',1,'a.png','2026-12-10',7);").unwrap();
    migration::upgrade(&mut db).unwrap();
    migration::upgrade(&mut db).unwrap();
    let item = db
        .query_row(
            "SELECT * FROM media_details WHERE id='before'",
            [],
            media_row,
        )
        .unwrap();
    assert_eq!(item.counts.like_count, 7);
    assert!(item.blob.preview_hash.is_none());
    assert_eq!(
        db.query_row(
            "SELECT preview_state FROM blobs WHERE storage_key=?",
            [&item.blob.key],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "missing"
    );
    assert_eq!(count(&db, "SELECT count(*) FROM direct_uploads"), 0);
    assert_eq!(count(&db, "PRAGMA user_version"), 6);
}
