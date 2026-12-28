use super::{counts_row, CatalogStore, CommunityError::*};
use crate::model::{digest, timestamp, token_matches, Counts};
use anyhow::{ensure, Result};
use linkify::LinkFinder;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Media,
    Collections,
}

impl Target {
    fn ids(self, id: &str) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Media => (Some(id), None),
            Self::Collections => (None, Some(id)),
        }
    }

    // Public and unlisted share the same interaction rules. Moderation
    // applies to the whole discussion, including when accessed by ID.
    fn counts(self, db: &Connection, id: &str) -> Result<Counts> {
        let sql = match self {
            Self::Media => "SELECT like_count,comment_count FROM media WHERE id=? AND moderation_status='approved'",
            Self::Collections => "SELECT like_count,comment_count FROM collections WHERE id=?",
        };
        Ok(db
            .prepare_cached(sql)?
            .query_row([id], counts_row)
            .optional()?
            .ok_or(Missing)?)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentInput {
    #[serde(default)]
    nickname: String,
    body: String,
    parent_id: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Comment {
    pub id: String,
    pub nickname: String,
    pub body: String,
    pub parent_id: Option<String>,
    pub parent_nickname: Option<String>,
    pub parent_body: Option<String>,
    pub created_at: String,
    #[serde(skip)]
    seq: i64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Order {
    #[default]
    Newest,
    Oldest,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct CommentQuery {
    sort: Order,
    cursor: Option<i64>,
    limit: Option<usize>,
}

#[derive(Serialize, Debug)]
pub struct Discussion {
    #[serde(flatten)]
    pub counts: Counts,
    pub liked: bool,
    pub items: Vec<Comment>,
    pub next_cursor: Option<i64>,
}

impl CatalogStore {
    pub fn set_like(&self, target: Target, id: &str, visitor: &str, liked: bool) -> Result<Counts> {
        let mut writer = self.db()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        target.counts(&tx, id)?;
        let (media, collection) = target.ids(id);
        let sql = if liked {
            "INSERT INTO likes(media_id,collection_id,visitor_hash) VALUES(?,?,unhex(?)) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM likes WHERE (media_id=? OR collection_id=?) AND visitor_hash=unhex(?)"
        };
        tx.execute(sql, params![media, collection, digest(visitor.as_bytes())])?;
        let counts = target.counts(&tx, id)?;
        tx.commit()?;
        Ok(counts)
    }

    pub fn discussion(
        &self,
        target: Target,
        id: &str,
        visitor: Option<&str>,
        query: CommentQuery,
    ) -> Result<Discussion> {
        let mut reader = self.read()?;
        let tx = reader.transaction()?;
        let counts = target.counts(&tx, id)?;
        let (media, collection) = target.ids(id);
        let liked = tx.prepare_cached(
            "SELECT 1 FROM likes WHERE (media_id=? OR collection_id=?) AND visitor_hash=unhex(?)"
        )?.exists(params![media,collection,visitor.map(|v|digest(v.as_bytes()))])?;
        let limit = query.limit.unwrap_or(30).clamp(1, 100);
        let (order, first) = match query.sort {
            Order::Oldest => ("> ?2 ORDER BY c.seq", 0),
            Order::Newest => ("< ?2 ORDER BY c.seq DESC", i64::MAX),
        };
        let column = match target {
            Target::Media => "media_id",
            Target::Collections => "collection_id",
        };
        let sql = format!(
            "SELECT c.seq,c.id,c.nickname,c.body,c.parent_id,p.nickname,substr(p.body,1,100),c.created_at
             FROM comments c LEFT JOIN comments p ON p.id=c.parent_id
             WHERE c.{column}=?1 AND c.seq {order} LIMIT ?3"
        );
        let mut items = tx
            .prepare_cached(&sql)?
            .query_map(params![id, query.cursor.unwrap_or(first), limit + 1], |r| {
                Ok(Comment {
                    seq: r.get(0)?,
                    id: r.get(1)?,
                    nickname: r.get(2)?,
                    body: r.get(3)?,
                    parent_id: r.get(4)?,
                    parent_nickname: r.get(5)?,
                    parent_body: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next_cursor = (items.len() > limit).then(|| {
            items.pop();
            items[limit - 1].seq
        });
        Ok(Discussion {
            counts,
            liked,
            items,
            next_cursor,
        })
    }

    pub fn add_comment(
        &self,
        target: Target,
        id: &str,
        input: CommentInput,
        token: &str,
    ) -> Result<String> {
        let nickname = input.nickname.trim();
        let body = input.body.trim();
        ensure!(
            nickname.chars().count() <= 32 && !nickname.chars().any(char::is_control),
            Invalid("昵称最多 32 个可见字符")
        );
        ensure!(
            !body.is_empty() && body.chars().count() <= 1000,
            Invalid("评论应为 1 到 1000 个字符")
        );
        let mut links = LinkFinder::new();
        links.url_must_have_scheme(false);
        ensure!(
            links.links(nickname).next().is_none() && links.links(body).nth(2).is_none(),
            Invalid("昵称不能包含链接，评论最多含两个链接")
        );

        let mut writer = self.db()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        target.counts(&tx, id)?;
        let (media, collection) = target.ids(id);
        if let Some(parent) = &input.parent_id {
            ensure!(tx.prepare_cached(
                "SELECT 1 FROM comments WHERE id=? AND parent_id IS NULL AND (media_id=? OR collection_id=?)"
            )?.exists(params![parent,media,collection])?, Invalid("只能回复同一讨论中的顶层评论"));
        }
        let comment_id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO comments(id,media_id,collection_id,nickname,body,parent_id,created_at,management_token_hash)
             VALUES(?,?,?,?,?,?,?,unhex(?))",
            params![comment_id,media,collection,nickname,body,input.parent_id,timestamp(),digest(token.as_bytes())],
        )?;
        tx.commit()?;
        Ok(comment_id)
    }

    // None is reserved for the authenticated admin route.
    pub fn delete_comment(&self, id: &str, token: Option<&str>) -> Result<()> {
        let mut writer = self.db()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(token) = token {
            let hash: String = tx
                .query_row(
                    "SELECT lower(hex(management_token_hash)) FROM comments WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Missing)?;
            ensure!(token_matches(token.as_bytes(), &hash), Forbidden);
        }
        ensure!(
            tx.execute("DELETE FROM comments WHERE id=?", [id])? == 1,
            Missing
        );
        tx.commit()?;
        Ok(())
    }

    pub fn report_comment(&self, id: &str, reason: &str) -> Result<()> {
        let added = self.db()?.execute(
            "INSERT INTO reports(comment_id,reason)
             SELECT c.id,? FROM comments c LEFT JOIN media m ON m.id=c.media_id
             WHERE c.id=? AND (c.collection_id IS NOT NULL OR m.moderation_status='approved')",
            params![reason, id],
        )?;
        ensure!(added == 1, Missing);
        Ok(())
    }
}
