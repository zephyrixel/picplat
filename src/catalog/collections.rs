use super::{
    counts_row, media_row, tags_row, visibility_row, CatalogStore, CommunityError::*, Media,
    Visibility,
};
use crate::model::{clean_tags, digest, timestamp, token_matches, Counts};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) const MAX_ITEMS: usize = 100;

#[derive(Serialize, Default, Debug)]
pub struct Collection {
    pub id: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
    pub tags: Vec<String>,
    pub created_at: String,
    #[serde(flatten)]
    pub counts: Counts,
    pub item_count: usize,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionEdit {
    title: Option<String>,
    description: Option<String>,
    visibility: Option<Visibility>,
    tags: Option<Vec<String>>,
    items: Option<Vec<Entry>>,
    #[serde(default)]
    confirm_unlisted: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    media_id: String,
    management_token: Option<String>,
}

pub(super) fn collection_row(row: &Row<'_>) -> rusqlite::Result<Collection> {
    let id: String = row.get(0)?;
    Ok(Collection {
        url: format!("/c/{id}"),
        id,
        title: row.get(1)?,
        description: row.get(2)?,
        visibility: visibility_row(row, 3)?,
        tags: tags_row(row, 4)?,
        created_at: row.get(5)?,
        counts: counts_row(row)?,
        item_count: row.get("item_count")?,
    })
}

fn summary(db: &Connection, id: &str) -> Result<Collection> {
    Ok(db
        .prepare_cached("SELECT * FROM collection_details WHERE id=?")?
        .query_row([id], collection_row)
        .optional()?
        .ok_or(Missing)?)
}

fn details(db: &Connection, id: &str) -> Result<(Collection, Vec<Media>)> {
    let collection = summary(db, id)?;
    let items = db
        .prepare_cached(
            "SELECT d.* FROM collection_items i JOIN media_details d ON d.id=i.media_id
         WHERE i.collection_id=? ORDER BY i.position",
        )?
        .query_map([id], media_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok((collection, items))
}

fn authorize(db: &Connection, id: &str, token: &str) -> Result<()> {
    let hash: String = db
        .query_row(
            "SELECT lower(hex(management_token_hash)) FROM collections WHERE id=?",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Missing)?;
    ensure!(token_matches(token.as_bytes(), &hash), Forbidden);
    Ok(())
}

// A submitted list is the entire desired order. Check it against the previous
// membership before replacing any rows. A reorder never needs to resend secrets.
fn replace_items(db: &Connection, id: &str, items: &[Entry], confirm: bool) -> Result<()> {
    ensure!(items.len() <= MAX_ITEMS, Invalid("集合最多可收录 100 项"));
    let mut seen = HashSet::new();
    let mut lookup = db.prepare_cached(
        "SELECT m.visibility,lower(hex(m.management_token_hash)),i.media_id IS NOT NULL
         FROM media m LEFT JOIN collection_items i ON i.media_id=m.id AND i.collection_id=?1
         WHERE m.id=?2 AND m.moderation_status='approved'",
    )?;
    for entry in items {
        ensure!(
            seen.insert(&entry.media_id),
            Invalid("集合中不能重复收录同一资源")
        );
        let (visibility, hash, retained): (Visibility, String, bool) = lookup
            .query_row(params![id, entry.media_id], |r| {
                Ok((visibility_row(r, 0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?
            .ok_or(Missing)?;
        if visibility == Visibility::Unlisted && !retained {
            ensure!(
                entry
                    .management_token
                    .as_ref()
                    .is_some_and(|t| token_matches(t.as_bytes(), &hash)),
                Forbidden
            );
            ensure!(confirm, ConfirmExposure);
        }
    }
    db.execute("DELETE FROM collection_items WHERE collection_id=?", [id])?;
    let mut insert = db.prepare_cached(
        "INSERT INTO collection_items(collection_id,position,media_id) VALUES(?,?,?)",
    )?;
    for (index, item) in items.iter().enumerate() {
        insert.execute(params![id, index, item.media_id])?;
    }
    Ok(())
}

impl CatalogStore {
    pub fn collection(&self, id: &str) -> Result<(Collection, Vec<Media>)> {
        let mut reader = self.read()?;
        let tx = reader.transaction()?;
        details(&tx, id)
    }

    pub fn save_collection(
        &self,
        id: Option<&str>,
        token: &str,
        edit: CollectionEdit,
    ) -> Result<(Collection, Vec<Media>)> {
        let mut writer = self.db()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = if let Some(id) = id {
            authorize(&tx, id, token)?;
            summary(&tx, id)?
        } else {
            Collection::default()
        };
        let was_public = previous.visibility == Visibility::Public;
        let visibility = edit.visibility.unwrap_or(previous.visibility);
        let title = edit.title.unwrap_or(previous.title);
        let description = edit.description.unwrap_or(previous.description);
        let (title, description) = (title.trim(), description.trim());
        ensure!(
            !title.is_empty()
                && title.chars().count() <= 120
                && !title.chars().any(char::is_control),
            Invalid("标题应为 1 到 120 个可见字符")
        );
        ensure!(
            description.chars().count() <= 2000,
            Invalid("简介最多 2000 个字符")
        );
        let mut tags = edit.tags.unwrap_or(previous.tags);
        clean_tags(&mut tags).map_err(Invalid)?;
        let tags = serde_json::to_string(&tags)?;
        let id = if let Some(id) = id {
            tx.execute(
                "UPDATE collections SET title=?,description=?,visibility=?,tags=? WHERE id=?",
                params![title, description, visibility.as_str(), tags, id],
            )?;
            id.to_owned()
        } else {
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO collections(id,title,description,visibility,tags,created_at,management_token_hash)
                 VALUES(?,?,?,?,?,?,unhex(?))",
                params![id,title,description,visibility.as_str(),tags,timestamp(),digest(token.as_bytes())],
            )?;
            id
        };
        let public = visibility == Visibility::Public;
        if let Some(items) = edit.items {
            replace_items(&tx, &id, &items, !public || edit.confirm_unlisted)?;
        }
        if public && !was_public && !edit.confirm_unlisted {
            let exposed = tx
                .prepare(
                    "SELECT 1 FROM collection_items i JOIN media m ON m.id=i.media_id
                 WHERE i.collection_id=? AND m.visibility='unlisted'",
                )?
                .exists([&id])?;
            ensure!(!exposed, ConfirmExposure);
        }
        let result = details(&tx, &id)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn delete_collection(&self, id: &str, token: &str) -> Result<()> {
        let mut writer = self.db()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize(&tx, id, token)?;
        tx.execute("DELETE FROM collections WHERE id=?", [id])?;
        tx.commit()?;
        Ok(())
    }
}
