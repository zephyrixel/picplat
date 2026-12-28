use super::CatalogStore;
use crate::model::DirectSession;
use anyhow::Result;
use rusqlite::{params, OptionalExtension, TransactionBehavior};

impl CatalogStore {
    pub fn approved_blob(&self, hash: &str) -> Result<bool> {
        Ok(self.read()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM media m JOIN blobs b ON b.seq=m.blob_id
             WHERE b.sha256=unhex(?) AND m.moderation_status='approved')",
            [hash],
            |row| row.get(0),
        )?)
    }

    // Reserve before issuing URLs or allocating an S3 multipart upload. Count
    // tickets as well as bytes so small abandoned uploads are bounded too.
    pub fn reserve_direct(
        &self,
        id: &str,
        session: &DirectSession,
        quota: u64,
        expires: i64,
    ) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let size = session.blob.size as u64 + session.preview_size;
        let (used, count): (u64, u64) = tx.query_row(
            "SELECT coalesce(sum(reserved),0),count(*) FROM direct_uploads WHERE reserved>0",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count >= 1024 || used.saturating_add(size) > quota {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO direct_uploads(id,hash,reserved,expires,session) VALUES(?,?,?,?,?)",
            params![
                id,
                session.blob.sha256,
                size,
                expires,
                serde_json::to_string(session)?
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn update_direct(&self, id: &str, session: &DirectSession, expires: i64) -> Result<()> {
        self.db()?.execute(
            "UPDATE direct_uploads SET session=?,expires=? WHERE id=?",
            params![serde_json::to_string(session)?, expires, id],
        )?;
        Ok(())
    }

    pub fn direct(&self, id: &str) -> Result<Option<DirectSession>> {
        let data = self.read()?.query_row(
            "SELECT session FROM direct_uploads WHERE id=? AND expires>unixepoch() AND reserved>0",
            [id], |row| row.get::<_,String>(0)).optional()?;
        Ok(data.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub fn close_direct(&self, id: &str, session: &DirectSession) -> Result<()> {
        self.db()?.execute(
            "UPDATE direct_uploads SET reserved=0,session=? WHERE id=?",
            params![serde_json::to_string(session)?, id],
        )?;
        Ok(())
    }

    pub fn other_direct(&self, hash: &str, id: &str) -> Result<bool> {
        Ok(self.read()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM direct_uploads WHERE hash=? AND id!=? AND reserved>0 AND expires>unixepoch())",
            [hash,id], |row| row.get(0))?)
    }

    pub fn expired_direct(&self, after: &str) -> Result<Vec<(String, DirectSession)>> {
        let db = self.read()?;
        let mut query = db.prepare(
            "SELECT id,session FROM direct_uploads WHERE expires<=unixepoch() AND id>? ORDER BY id LIMIT 100")?;
        let rows = query.query_map([after], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (id, data) = row?;
            Ok((id, serde_json::from_str(&data)?))
        })
        .collect()
    }

    pub fn forget_direct(&self, id: &str) -> Result<()> {
        self.db()?
            .execute("DELETE FROM direct_uploads WHERE id=?", [id])?;
        Ok(())
    }
}
