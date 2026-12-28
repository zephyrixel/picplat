use super::{collections::collection_row, media_row, CatalogStore, Collection, Media};
use crate::model::Counts;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::{params, Connection, Params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    #[default]
    Newest,
    Oldest,
    Largest,
    Likes,
    Comments,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Search {
    q: String,
    tag: String,
    sort: Sort,
    limit: Option<usize>,
    #[serde(skip_serializing)]
    cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    search: Search,
    id: String,
    created_at: String,
    #[serde(alias = "size")]
    rank: i64,
    #[serde(default)]
    collections: bool,
}

// Avoid sorting all matches of a very common word or tag. Check for a
// 513th match, then either drive the query from the matching rowids
// or walk the gallery index and stop as soon as a page is full.
fn selective(
    db: &Connection,
    candidates: &'static str,
    args: impl Params,
) -> rusqlite::Result<bool> {
    let mut probe = String::from(candidates);
    probe.push_str(" LIMIT 1 OFFSET 512");
    Ok(!db.prepare_cached(&probe)?.exists(args)?)
}

const TAG: &str =
    "SELECT mt.media_id FROM tags t JOIN media_tags mt ON mt.tag_id=t.id WHERE t.name=?2";
const SUBSTRING: &str = "SELECT rowid FROM gallery_search WHERE gallery_search MATCH lower(?1)";
const SHORT_TAG: &str = "SELECT mt.media_id FROM tags t CROSS JOIN media_tags mt ON mt.tag_id=t.id
                         WHERE instr(lower(t.name),lower(?1))";

// Only fixed SQL fragments enter the statement cache. Omitting inactive
// predicates keeps the index range usable on deep cursor pages.
fn list_sql<'a>(
    db: &Connection,
    search: &'a Search,
    after: bool,
    phrase: &'a str,
) -> rusqlite::Result<(String, &'a str)> {
    let (q, tag, sort) = (search.q.trim(), search.tag.trim(), search.sort);
    let by_tag = !tag.is_empty() && selective(db, TAG, params![q, tag])?;
    let by_text = !by_tag && !phrase.is_empty() && selective(db, SUBSTRING, [phrase])?;
    let ranked = sort == Sort::Largest && !by_tag && !by_text;
    let mut sql = String::from(if ranked {
        "SELECT d.* FROM blobs ranked CROSS JOIN media_details d ON d.seq=ranked.seq"
    } else {
        "SELECT d.* FROM media_details d"
    });
    sql.push_str(" WHERE d.visibility='public' AND d.moderation_status='approved'");
    if by_tag || by_text {
        sql.push_str(" AND d.media_seq IN (");
        sql.push_str(if by_tag { TAG } else { SUBSTRING });
        sql.push(')');
    }
    if !tag.is_empty() && !by_tag {
        sql.push_str(
            " AND EXISTS(SELECT 1 FROM media_tags WHERE media_id=d.media_seq
                      AND tag_id=(SELECT id FROM tags WHERE name=?2))",
        );
    }
    if !q.is_empty() && !by_text {
        sql.push_str(" AND (instr(lower(d.display_name),lower(?1)) OR ");
        // FTS5 trigrams require three characters. For shorter searches,
        // scan the distinct tag dictionary once if it yields only a few hits.
        if !by_tag && phrase.is_empty() && selective(db, SHORT_TAG, [q])? {
            sql.push_str("d.media_seq IN (");
            sql.push_str(SHORT_TAG);
            sql.push(')');
        } else {
            sql.push_str(
                "EXISTS(SELECT 1 FROM media_tags mt JOIN tags t ON t.id=mt.tag_id
                          WHERE mt.media_id=d.media_seq AND instr(lower(t.name),lower(?1)))",
            );
        }
        sql.push(')');
    }
    append_order(&mut sql, sort, after, ranked);
    Ok((sql, if by_text { phrase } else { q }))
}

#[derive(Debug)]
pub enum SearchError {
    InvalidCursor,
    UnsupportedSort,
    Storage(anyhow::Error),
}

fn append_order(sql: &mut String, sort: Sort, after: bool, ranked: bool) {
    if after {
        sql.push_str(match sort {
            Sort::Newest => " AND (d.created_at,d.id) < (?4,?3)",
            Sort::Oldest => " AND (d.created_at,d.id) > (?4,?3)",
            Sort::Likes => " AND (d.like_count,d.created_at,d.id) < (?5,?4,?3)",
            Sort::Comments => " AND (d.comment_count,d.created_at,d.id) < (?5,?4,?3)",
            Sort::Largest if ranked => " AND ranked.size<=?5 AND (ranked.size<?5 OR d.id>?3)",
            Sort::Largest => " AND (d.size<?5 OR (d.size=?5 AND d.id>?3))",
        });
    }
    sql.push_str(match sort {
        Sort::Newest => " ORDER BY d.created_at DESC,d.id DESC",
        Sort::Oldest => " ORDER BY d.created_at,d.id",
        Sort::Likes => " ORDER BY d.like_count DESC,d.created_at DESC,d.id DESC",
        Sort::Comments => " ORDER BY d.comment_count DESC,d.created_at DESC,d.id DESC",
        Sort::Largest if ranked => " ORDER BY ranked.size DESC,d.id",
        Sort::Largest => " ORDER BY d.size DESC,d.id",
    });
    sql.push_str(" LIMIT ?6");
}

impl Search {
    fn after(&mut self, collections: bool) -> Result<Option<Cursor>, SearchError> {
        self.cursor
            .take()
            .map(|s| {
                URL_SAFE_NO_PAD
                    .decode(s)
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<Cursor>(&raw).ok())
                    .filter(|c| c.search == *self && c.collections == collections)
                    .ok_or(SearchError::InvalidCursor)
            })
            .transpose()
    }
}

type Page<T> = (Vec<T>, Option<String>);

trait Listing: Sized {
    const COLLECTIONS: bool;
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self>;
    fn key(&self) -> (&str, &str, Counts, i64);
}

impl Listing for Media {
    const COLLECTIONS: bool = false;
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        media_row(row)
    }
    fn key(&self) -> (&str, &str, Counts, i64) {
        (&self.id, &self.created_at, self.counts, self.blob.size)
    }
}

impl Listing for Collection {
    const COLLECTIONS: bool = true;
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        collection_row(row)
    }
    fn key(&self) -> (&str, &str, Counts, i64) {
        (&self.id, &self.created_at, self.counts, 0)
    }
}

impl CatalogStore {
    pub fn list(&self, search: Search) -> Result<Page<Media>, SearchError> {
        self.page(search)
    }

    pub fn list_collections(&self, search: Search) -> Result<Page<Collection>, SearchError> {
        if search.sort == Sort::Largest {
            return Err(SearchError::UnsupportedSort);
        }
        self.page(search)
    }

    fn page<T: Listing>(&self, mut search: Search) -> Result<Page<T>, SearchError> {
        let after = search.after(T::COLLECTIONS)?;
        self.query_page(search, after).map_err(SearchError::Storage)
    }

    fn query_page<T: Listing>(
        &self,
        search: Search,
        after: Option<Cursor>,
    ) -> anyhow::Result<Page<T>> {
        let limit = search.limit.unwrap_or(40).clamp(1, 100);
        let q = search.q.trim();
        if q.chars().any(char::is_control) {
            return Ok((Vec::new(), None));
        }
        let db = self.read()?;
        let phrase;
        let (sql, term) = if T::COLLECTIONS {
            let mut sql =
                String::from("SELECT d.* FROM collection_details d WHERE d.visibility='public'");
            if !q.is_empty() {
                sql.push_str(" AND (instr(lower(d.title),lower(?1)) OR instr(lower(d.description),lower(?1))
                    OR EXISTS(SELECT 1 FROM json_each(d.tags) WHERE instr(lower(value),lower(?1))))");
            }
            if !search.tag.trim().is_empty() {
                sql.push_str(" AND EXISTS(SELECT 1 FROM json_each(d.tags) WHERE value=?2)");
            }
            append_order(&mut sql, search.sort, after.is_some(), false);
            (sql, q)
        } else {
            // FTS operators and wildcard characters are literal in a substring.
            phrase = if q.chars().nth(2).is_some() {
                format!("\"{}\"", q.replace('"', "\"\""))
            } else {
                String::new()
            };
            list_sql(&db, &search, after.is_some(), &phrase)?
        };
        let c = after.as_ref();
        let mut items = db
            .prepare_cached(&sql)?
            .query_map(
                params![
                    term,
                    search.tag.trim(),
                    c.map(|v| &v.id),
                    c.map(|v| &v.created_at),
                    c.map(|v| v.rank),
                    limit + 1
                ],
                T::row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let next = if items.len() > limit {
            items.pop();
            let (id, created_at, counts, size) = items[limit - 1].key();
            let rank = match search.sort {
                Sort::Likes => counts.like_count,
                Sort::Comments => counts.comment_count,
                _ => size,
            };
            Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&Cursor {
                search,
                id: id.to_owned(),
                created_at: created_at.to_owned(),
                rank,
                collections: T::COLLECTIONS,
            })?))
        } else {
            None
        };
        Ok((items, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Blob, Metadata, Visibility};
    use serde_json::json;

    #[test]
    fn pagination_is_stable_filtered_and_public_only() {
        let db = CatalogStore::open(":memory:").unwrap();
        let mut item = Media::new(
            Blob {
                preview_hash: None,
                sha256: crate::model::digest(b"x"),
                key: "_blobs/x.png".into(),
                size: 10,
                content_type: "image/png".into(),
                kind: crate::model::Kind::Image,
                duration: None,
                width: Some(16),
                height: Some(9),
            },
            Metadata {
                display_name: "SunSet.png".into(),
                visibility: Visibility::Public,
                tags: vec!["海边".into()],
            },
        );
        for id in ["b", "c", "a", "pending", "rejected", "secret"] {
            item.id = id.into();
            item.moderation_status = match id {
                "pending" => crate::model::ModerationStatus::Pending,
                "rejected" => crate::model::ModerationStatus::Rejected,
                _ => crate::model::ModerationStatus::Approved,
            };
            if id == "secret" {
                item.meta.visibility = Visibility::Unlisted
            }
            db.insert(&item).unwrap();
        }
        for (sort, order) in [
            ("newest", ["c", "b", "a"]),
            ("oldest", ["a", "b", "c"]),
            ("largest", ["a", "b", "c"]),
        ] {
            let mut query = Search {
                q: "suns".into(),
                tag: "海边".into(),
                sort: serde_json::from_value(json!(sort)).unwrap(),
                limit: Some(1),
                cursor: None,
            };
            for (index, expected) in order.iter().enumerate() {
                let (page, next) = db.list(query.clone()).unwrap();
                assert_eq!(page.len(), 1);
                assert_eq!(&page[0].id, expected);
                assert_eq!(next.is_some(), index != 2);
                query.cursor = next;
                if index == 0 {
                    assert!(db
                        .list(Search {
                            q: "other".into(),
                            ..query.clone()
                        })
                        .is_err());
                    assert!(db
                        .list(Search {
                            limit: Some(2),
                            ..query.clone()
                        })
                        .is_err());
                    assert!(db
                        .list(Search {
                            tag: "山".into(),
                            ..query.clone()
                        })
                        .is_err());
                }
            }
        }
        assert!(db
            .list(Search {
                cursor: Some("invalid".into()),
                ..Default::default()
            })
            .is_err());
        assert_eq!(
            db.list(Search {
                q: "海边".into(),
                ..Default::default()
            })
            .unwrap()
            .0
            .len(),
            3
        );
        for id in ["a", "b", "c", "pending", "secret", "rejected"] {
            let row = db.get(id).unwrap().unwrap();
            assert_eq!(db.remove(&row).unwrap(), id == "rejected");
        }
        assert!(db.blob(&item.blob.sha256).unwrap().is_none());
        assert_eq!(db.unused_blobs().unwrap(), ["_blobs/x.png"]);
        assert!(db.source("_blobs/x.png").unwrap().is_none());
        db.forget_blob("_blobs/x.png").unwrap();
        assert!(db.unused_blobs().unwrap().is_empty());
    }
}

#[cfg(test)]
#[path = "benchmark.rs"]
mod benchmark;
