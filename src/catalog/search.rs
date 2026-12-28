use super::{media_row, CatalogStore, Media, SELECT_MEDIA};
use crate::error::{api_error, catalog_failure, ApiResult};
use axum::http::StatusCode;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    #[default]
    Newest,
    Oldest,
    Largest,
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
    size: i64,
}

impl CatalogStore {
    pub fn list(&self, mut search: Search) -> ApiResult<(Vec<Media>, Option<String>)> {
        let limit = search.limit.unwrap_or(40).clamp(1, 100);
        let after = search
            .cursor
            .take()
            .map(|s| {
                URL_SAFE_NO_PAD
                    .decode(s)
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<Cursor>(&raw).ok())
                    .filter(|c| c.search == search)
                    .ok_or_else(|| api_error(StatusCode::BAD_REQUEST, "游标无效或筛选条件已改变"))
            })
            .transpose()?;
        let (condition, order) = match search.sort {
            Sort::Newest => (
                "(m.created_at,m.id) < (?4,?3)",
                "m.created_at DESC,m.id DESC",
            ),
            Sort::Oldest => ("(m.created_at,m.id) > (?4,?3)", "m.created_at,m.id"),
            Sort::Largest => ("b.size < ?5 OR (b.size=?5 AND m.id>?3)", "b.size DESC,m.id"),
        };
        let sql = format!(
            "{SELECT_MEDIA}
            WHERE m.visibility='public' AND m.moderation_status='approved'
            AND (?1='' OR instr(lower(m.display_name),lower(?1)) OR EXISTS
                (SELECT 1 FROM json_each(m.tags) WHERE instr(lower(value),lower(?1))))
            AND (?2='' OR EXISTS (SELECT 1 FROM json_each(m.tags) WHERE value=?2))
            AND (?3 IS NULL OR {condition})
            ORDER BY {order} LIMIT ?6"
        );
        let c = after.as_ref();
        let mut items = self
            .db()
            .map_err(catalog_failure)?
            .prepare(&sql)
            .map_err(catalog_failure)?
            .query_map(
                params![
                    search.q.trim(),
                    search.tag.trim(),
                    c.map(|v| &v.id),
                    c.map(|v| &v.created_at),
                    c.map(|v| v.size),
                    limit + 1
                ],
                media_row,
            )
            .map_err(catalog_failure)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(catalog_failure)?;
        let next = if items.len() > limit {
            items.pop();
            let last = &items[limit - 1];
            Some(
                URL_SAFE_NO_PAD.encode(
                    serde_json::to_vec(&Cursor {
                        search,
                        id: last.id.clone(),
                        created_at: last.created_at.clone(),
                        size: last.blob.size,
                    })
                    .expect("serializable cursor"),
                ),
            )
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
                sha256: "x".into(),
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
            item.moderation_status = if matches!(id, "pending" | "rejected") {
                id
            } else {
                "approved"
            }
            .into();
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
        assert!(db.blob("x").unwrap().is_none());
        assert_eq!(db.unused_blobs().unwrap(), ["_blobs/x.png"]);
        assert!(db.source("_blobs/x.png").unwrap().is_none());
        db.forget_blob("_blobs/x.png").unwrap();
        assert!(db.unused_blobs().unwrap().is_empty());
    }
}
