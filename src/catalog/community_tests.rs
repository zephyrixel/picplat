use super::*;
use crate::model::digest;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::sync::Arc;

fn input<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn media(db: &CatalogStore, id: &str, visibility: Visibility) -> Media {
    let mut item = Media::new(
        Blob {
            preview_hash: None,
            sha256: digest(b"x"),
            key: "_blobs/x.jpg".into(),
            size: 10,
            content_type: "image/jpeg".into(),
            kind: Kind::Image,
            duration: None,
            width: None,
            height: None,
        },
        Metadata {
            display_name: format!("{id}.jpg"),
            visibility,
            ..Default::default()
        },
    );
    item.id = id.into();
    item.management_token_hash = Some(digest(b"mine"));
    item.created_at = "2026-01-02".into();
    db.insert(&item).unwrap();
    item
}

fn create(db: &CatalogStore, edit: Value) -> Collection {
    db.save_collection(None, "curator", input(edit)).unwrap().0
}

#[test]
fn v3_upgrade_keeps_reports_and_import_state_and_reopens_with_social_data() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite");
    let path = file.to_str().unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    db.execute_batch(
        "PRAGMA user_version=3;
         INSERT INTO catalog_state VALUES('imported');
         INSERT INTO blobs(sha256,storage_key,size,content_type) VALUES(zeroblob(32),'x.jpg',1,'image/jpeg');
         INSERT INTO media(id,blob_id,display_name,created_at) VALUES('old',1,'still.jpg','2026-01-01');
         INSERT INTO reports(media_id,reason) VALUES('old','legacy');",
    ).unwrap();
    drop(db);
    let db = CatalogStore::open(path).unwrap();
    assert!(db.imported().unwrap());
    assert_eq!(db.get("old").unwrap().unwrap().counts.like_count, 0);
    db.set_like(Target::Media, "old", "visitor", true).unwrap();
    let collection = create(&db, json!({"title":"old site"}));
    drop(db);
    let db = CatalogStore::open(path).unwrap();
    assert_eq!(db.reports(10).unwrap()[0].reason, "legacy");
    assert_eq!(db.get("old").unwrap().unwrap().counts.like_count, 1);
    assert_eq!(db.collection(&collection.id).unwrap().0.title, "old site");
    assert!(!db
        .read()
        .unwrap()
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap());
}

#[test]
fn membership_is_ordered_authorized_and_revoked_in_the_media_transaction() {
    let db = CatalogStore::open(":memory:").unwrap();
    let mut other = media(&db, "public", Visibility::Public);
    let mut own = media(&db, "private", Visibility::Unlisted);
    let c = create(&db, json!({"title":" First "}));
    assert_eq!(c.title, "First");
    assert_eq!(c.visibility, Visibility::Unlisted);
    assert_eq!(c.item_count, 0);
    let edit = |body| db.save_collection(Some(&c.id), "curator", input(body));
    assert!(db
        .save_collection(Some(&c.id), "wrong", input(json!({"title":"bad"})))
        .is_err());
    assert!(db.delete_collection(&c.id, "wrong").is_err());
    assert!(edit(json!({"items":[{"media_id":"private"}]})).is_err());
    assert!(edit(json!({"items":[{"media_id":"private","management_token":"other"}]})).is_err());
    let (_, list) = edit(
        json!({"items":[{"media_id":"public"},{"media_id":"private","management_token":"mine"}]}),
    )
    .unwrap();
    assert_eq!(list[1].id, own.id);
    assert!(edit(json!({"visibility":"public","title":"rollback"})).is_err());
    assert_eq!(db.collection(&c.id).unwrap().0.title, "First");
    let (c2,list) = edit(json!({"visibility":"public","confirm_unlisted":true,"items":[{"media_id":"private"},{"media_id":"public"}]})).unwrap();
    assert_eq!(list[0].id, own.id);
    assert_eq!(list[0].meta.visibility, Visibility::Unlisted);
    assert_eq!(c2.item_count, 2);
    assert_eq!(db.list(Search::default()).unwrap().0.len(), 1);
    other.meta.visibility = Visibility::Unlisted;
    db.update(&other).unwrap();
    let (c2, list) = db.collection(&c.id).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(c2.item_count, 1);
    assert_eq!(list[0].id, own.id);
    assert!(edit(json!({"items":[{"media_id":"public","management_token":"mine"}]})).is_err());
    other.meta.visibility = Visibility::Public;
    db.update(&other).unwrap();
    assert_eq!(db.collection(&c.id).unwrap().0.item_count, 1);
    own.moderation_status = ModerationStatus::Rejected;
    db.update(&own).unwrap();
    assert!(db.collection(&c.id).unwrap().1.is_empty());
    assert!(edit(
        json!({"items":[{"media_id":"private","management_token":"mine"}],"confirm_unlisted":true})
    )
    .is_err());
    edit(json!({"items":[{"media_id":"public"}]})).unwrap();
    db.remove(&other).unwrap();
    assert!(db.collection(&c.id).unwrap().1.is_empty());
    db.delete_collection(&c.id, "curator").unwrap();
    assert!(db.contains(&own.id).unwrap());
}

#[test]
fn item_limit_and_duplicate_checks_are_atomic() {
    let db = CatalogStore::open(":memory:").unwrap();
    let mut items: Vec<_> = (0..=collections::MAX_ITEMS)
        .map(|i| {
            let m = media(&db, &i.to_string(), Visibility::Public);
            json!({"media_id":m.id})
        })
        .collect();
    let save = |v: &[Value]| {
        db.save_collection(
            None,
            "me",
            input(json!({"title":"A","visibility":"public","items":v})),
        )
    };
    assert!(save(&items).is_err());
    items.pop();
    let (c, list) = save(&items).unwrap();
    assert_eq!(list.len(), collections::MAX_ITEMS);
    items[1] = items[0].clone();
    assert!(save(&items).is_err());
    assert_eq!(db.list_collections(Search::default()).unwrap().0.len(), 1);
    db.delete_collection(&c.id, "me").unwrap();
    assert!(db.contains("0").unwrap());
}

#[test]
fn duplicate_and_concurrent_votes_are_idempotent_and_do_not_touch_manifests() {
    let db = Arc::new(CatalogStore::open(":memory:").unwrap());
    let m = media(&db, "private", Visibility::Unlisted);
    let before = serde_json::to_value(m).unwrap();
    std::thread::scope(|scope| {
        for n in 0..16 {
            let db = db.clone();
            scope.spawn(move || {
                for _ in 0..3 {
                    db.set_like(Target::Media, "private", &(n % 4).to_string(), true)
                        .unwrap();
                }
                db.add_comment(
                    Target::Media,
                    "private",
                    input(json!({"body":"hello"})),
                    "token",
                )
                .unwrap();
            });
        }
    });
    let after = db.get("private").unwrap().unwrap();
    assert_eq!(after.counts.like_count, 4);
    assert_eq!(after.counts.comment_count, 16);
    assert_eq!(serde_json::to_value(after).unwrap(), before);
    for _ in 0..2 {
        assert_eq!(
            db.set_like(Target::Media, "private", "2", false)
                .unwrap()
                .like_count,
            3
        );
    }
    assert!(
        db.discussion(Target::Media, "private", Some("1"), CommentQuery::default())
            .unwrap()
            .liked
    );
    assert!(db
        .list(input(json!({"sort":"comments"})))
        .unwrap()
        .0
        .is_empty());
    let mut m = db.get("private").unwrap().unwrap();
    m.moderation_status = ModerationStatus::Pending;
    db.update(&m).unwrap();
    assert!(db
        .discussion(Target::Media, "private", None, CommentQuery::default())
        .is_err());
    assert!(db.set_like(Target::Media, "private", "2", true).is_err());
    assert!(db
        .add_comment(Target::Media, "private", input(json!({"body":"x"})), "t")
        .is_err());
}

#[test]
fn comments_are_one_level_scoped_pageable_and_moderated() {
    let db = CatalogStore::open(":memory:").unwrap();
    media(&db, "m", Visibility::Public);
    let c = create(&db, json!({"title":"private"}));
    let post = |data| db.add_comment(Target::Collections, &c.id, input(data), "author");
    for invalid in [
        json!({"body":"  "}),
        json!({"body":"繁".repeat(1001)}),
        json!({"body":"x","nickname":"x".repeat(33)}),
        json!({"body":"https://one.org www.two.org https://three.org"}),
        json!({"body":"x","nickname":"https://spam.org"}),
    ] {
        assert!(post(invalid).is_err());
    }
    let root = post(json!({"body":" hello ","nickname":" A "})).unwrap();
    let reply = post(json!({"body":"reply","parent_id":root})).unwrap();
    assert!(post(json!({"body":"deeper","parent_id":reply})).is_err());
    assert!(db
        .add_comment(
            Target::Media,
            "m",
            input(json!({"body":"cross","parent_id":root})),
            "a"
        )
        .is_err());
    let read = |q| {
        db.discussion(Target::Collections, &c.id, None, input(q))
            .unwrap()
    };
    let page = read(json!({"limit":1}));
    assert_eq!(page.items[0].id, reply);
    assert_eq!(page.items[0].parent_body.as_deref(), Some("hello"));
    assert_eq!(page.counts.comment_count, 2);
    assert_eq!(read(json!({"cursor":page.next_cursor})).items[0].id, root);
    assert_eq!(read(json!({"sort":"oldest"})).items[0].id, root);
    db.report_comment(&reply, "spam").unwrap();
    let report = db.reports(5).unwrap().pop().unwrap();
    assert_eq!(report.comment_id.as_ref(), Some(&reply));
    assert_eq!(report.comment_body.as_deref(), Some("reply"));
    assert!(db.delete_comment(&root, Some("other")).is_err());
    db.delete_comment(&root, Some("author")).unwrap();
    let remaining = read(json!({}));
    assert_eq!(remaining.counts.comment_count, 1);
    assert!(remaining.items[0].parent_id.is_none());
    assert!(remaining.items[0].parent_body.is_none());
    db.delete_comment(&reply, None).unwrap();
    assert!(db.reports(5).unwrap().is_empty());
    assert_eq!(read(json!({})).counts.comment_count, 0);
}

#[test]
fn search_and_rank_both_lists_with_ties_and_private_leaders() {
    let db = CatalogStore::open(":memory:").unwrap();
    let mut ids = Vec::new();
    for i in 0..5 {
        let public = i != 4;
        let m = media(
            &db,
            &i.to_string(),
            if public {
                Visibility::Public
            } else {
                Visibility::Unlisted
            },
        );
        let c = create(
            &db,
            json!({"title":format!("Spring {i}"),"tags":["landscape"],"visibility":m.meta.visibility}),
        );
        db.save_collection(
            Some(&c.id),
            "curator",
            input(json!({"description":"sunlit 山谷"})),
        )
        .unwrap();
        for (target, id) in [(Target::Collections, &c.id), (Target::Media, &m.id)] {
            for n in 0..[1, 3, 1, 0, 4][i] {
                db.set_like(target, id, &n.to_string(), true).unwrap();
            }
            for _ in 0..[2, 0, 1, 1, 5][i] {
                db.add_comment(target, id, input(json!({"body":"yes"})), "x")
                    .unwrap();
            }
        }
        ids.push(c.id);
    }
    for term in ["SPRING", "山谷", "sunLit", "land", "scape"] {
        assert_eq!(
            db.list_collections(input(json!({"q":term})))
                .unwrap()
                .0
                .len(),
            4
        );
    }
    for (sort, expected) in [
        ("newest", [3, 2, 1, 0]),
        ("likes", [1, 2, 0, 3]),
        ("comments", [0, 3, 2, 1]),
    ] {
        let mut mc = None::<String>;
        let mut cc = None::<String>;
        for i in expected {
            let (m, next) = db
                .list(input(json!({"sort":sort,"cursor":mc,"limit":1})))
                .unwrap();
            assert_eq!(m[0].id, i.to_string());
            mc = next;
            let (c, next) = db
                .list_collections(input(
                    json!({"sort":sort,"cursor":cc,"limit":1,"q":"山谷","tag":"landscape"}),
                ))
                .unwrap();
            assert_eq!(c[0].id, ids[i]);
            cc = next;
            if let Some(cursor) = &mc {
                assert!(db
                    .list_collections(input(json!({"sort":sort,"cursor":cursor,"limit":1})))
                    .is_err());
            }
        }
        assert!(mc.is_none() && cc.is_none());
    }
}

#[test]
fn collection_validation_and_cascades_keep_related_media_interactions() {
    let db = CatalogStore::open(":memory:").unwrap();
    let m = media(&db, "m", Visibility::Public);
    for invalid in [
        json!({"title":"   "}),
        json!({"title":"line\nbreak"}),
        json!({"title":"a".repeat(121)}),
        json!({"title":"t","description":"字".repeat(2001)}),
        json!({"title":"t","tags":["   "]}),
    ] {
        assert!(db.save_collection(None, "curator", input(invalid)).is_err());
    }
    let c = create(
        &db,
        json!({
            "title":"字".repeat(120),"description":"字".repeat(2000),"tags":[" lake ","lake"],
            "items":[{"media_id":m.id}]
        }),
    );
    assert_eq!(c.tags, ["lake"]);
    assert_eq!(c.url, format!("/c/{}", c.id));
    for (target, id) in [(Target::Collections, &c.id), (Target::Media, &m.id)] {
        db.set_like(target, id, "visitor", true).unwrap();
        let comment = db
            .add_comment(target, id, input(json!({"body":"hello"})), "token")
            .unwrap();
        db.report_comment(&comment, "report").unwrap();
    }
    let (changed, items) = db
        .save_collection(Some(&c.id), "curator", input(json!({"description":""})))
        .unwrap();
    assert!(changed.description.is_empty());
    assert_eq!(changed.title, c.title);
    assert_eq!(changed.counts.comment_count, 1);
    assert_eq!(items[0].counts.like_count, 1);
    db.delete_collection(&c.id, "curator").unwrap();
    assert_eq!(db.reports(5).unwrap().len(), 1);
    let thread = db
        .discussion(
            Target::Media,
            &m.id,
            Some("visitor"),
            CommentQuery::default(),
        )
        .unwrap();
    assert!(thread.liked);
    assert_eq!(thread.items.len(), 1);
    db.remove(&m).unwrap();
    let reader = db.read().unwrap();
    for table in ["likes", "comments", "reports", "collection_items"] {
        assert!(!reader
            .prepare(&format!("SELECT 1 FROM {table}"))
            .unwrap()
            .exists([])
            .unwrap());
    }
}
