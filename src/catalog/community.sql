-- v4. Counts belong to the catalog, never to a blob or its recovery manifest.
ALTER TABLE media ADD COLUMN like_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media ADD COLUMN comment_count INTEGER NOT NULL DEFAULT 0;
CREATE INDEX media_likes_idx ON media(like_count DESC,created_at DESC,id DESC)
    WHERE visibility='public' AND moderation_status='approved';
CREATE INDEX media_comments_idx ON media(comment_count DESC,created_at DESC,id DESC)
    WHERE visibility='public' AND moderation_status='approved';

DROP VIEW media_details;
CREATE VIEW media_details AS
SELECT m.id, m.display_name, m.visibility,
       (SELECT json_group_array(name) FROM
            (SELECT t.name FROM media_tags mt JOIN tags t ON t.id=mt.tag_id
             WHERE mt.media_id=m.seq ORDER BY mt.position)) AS tags,
       CASE WHEN m.management_token_hash IS NOT NULL THEN lower(hex(m.management_token_hash)) END
           AS management_token_hash,
       m.created_at, m.moderation_status, m.legacy_key,
       b.*, m.seq AS media_seq, m.like_count, m.comment_count
FROM media m JOIN blob_details b ON b.seq=m.blob_id;

CREATE TABLE collections (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    visibility TEXT NOT NULL DEFAULT 'unlisted' CHECK(visibility IN ('public','unlisted')),
    tags TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tags)),
    created_at TEXT NOT NULL,
    management_token_hash BLOB NOT NULL CHECK(length(management_token_hash)=32),
    like_count INTEGER NOT NULL DEFAULT 0,
    comment_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX collections_newest_idx ON collections(created_at DESC,id DESC) WHERE visibility='public';
CREATE INDEX collections_likes_idx ON collections(like_count DESC,created_at DESC,id DESC) WHERE visibility='public';
CREATE INDEX collections_comments_idx ON collections(comment_count DESC,created_at DESC,id DESC) WHERE visibility='public';
CREATE TABLE collection_items (
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    media_id TEXT NOT NULL REFERENCES media(id) ON DELETE CASCADE,
    PRIMARY KEY(collection_id,position),
    UNIQUE(media_id,collection_id)
) WITHOUT ROWID;
-- Insertion authorizes the reference. Revoke it permanently when the owner
-- withdraws public access or moderation takes the media down.
CREATE TRIGGER revoke_membership AFTER UPDATE OF visibility,moderation_status ON media
WHEN (OLD.visibility='public' AND NEW.visibility='unlisted') OR NEW.moderation_status<>'approved'
BEGIN
    DELETE FROM collection_items WHERE media_id=NEW.id;
END;
CREATE VIEW collection_details AS
SELECT id,title,description,visibility,tags,created_at,like_count,comment_count,
       (SELECT count(*) FROM collection_items WHERE collection_id=c.id) AS item_count
FROM collections c;

-- Exactly one owner. Both kinds get real foreign keys, including cascades.
CREATE TABLE likes (
    media_id TEXT REFERENCES media(id) ON DELETE CASCADE,
    collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
    visitor_hash BLOB NOT NULL CHECK(length(visitor_hash)=32),
    CHECK((media_id IS NULL) <> (collection_id IS NULL))
);
CREATE UNIQUE INDEX likes_media_idx ON likes(media_id,visitor_hash) WHERE media_id IS NOT NULL;
CREATE UNIQUE INDEX likes_collection_idx ON likes(collection_id,visitor_hash) WHERE collection_id IS NOT NULL;
CREATE TABLE comments (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    media_id TEXT REFERENCES media(id) ON DELETE CASCADE,
    collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
    parent_id TEXT REFERENCES comments(id) ON DELETE SET NULL,
    nickname TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    management_token_hash BLOB NOT NULL CHECK(length(management_token_hash)=32),
    CHECK((media_id IS NULL) <> (collection_id IS NULL))
);
CREATE INDEX comments_media_idx ON comments(media_id,seq) WHERE media_id IS NOT NULL;
CREATE INDEX comments_collection_idx ON comments(collection_id,seq) WHERE collection_id IS NOT NULL;
CREATE INDEX comments_parent_idx ON comments(parent_id) WHERE parent_id IS NOT NULL;

-- Only successful row changes affect ranks. This covers duplicate requests,
-- cascaded deletes and moderator removals in the same transaction.
CREATE TRIGGER like_added AFTER INSERT ON likes BEGIN
    UPDATE media SET like_count=like_count+1 WHERE id=NEW.media_id;
    UPDATE collections SET like_count=like_count+1 WHERE id=NEW.collection_id;
END;
CREATE TRIGGER like_removed AFTER DELETE ON likes BEGIN
    UPDATE media SET like_count=like_count-1 WHERE id=OLD.media_id;
    UPDATE collections SET like_count=like_count-1 WHERE id=OLD.collection_id;
END;
CREATE TRIGGER comment_added AFTER INSERT ON comments BEGIN
    UPDATE media SET comment_count=comment_count+1 WHERE id=NEW.media_id;
    UPDATE collections SET comment_count=comment_count+1 WHERE id=NEW.collection_id;
END;
CREATE TRIGGER comment_removed AFTER DELETE ON comments BEGIN
    UPDATE media SET comment_count=comment_count-1 WHERE id=OLD.media_id;
    UPDATE collections SET comment_count=comment_count-1 WHERE id=OLD.collection_id;
END;

ALTER TABLE reports RENAME TO media_reports;
CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    media_id TEXT REFERENCES media(id) ON DELETE CASCADE,
    comment_id TEXT REFERENCES comments(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK(length(reason)>0),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK((media_id IS NULL) <> (comment_id IS NULL))
);
INSERT INTO reports(id,media_id,reason,created_at)
    SELECT id,media_id,reason,created_at FROM media_reports;
DROP TABLE media_reports;
CREATE INDEX reports_media_idx ON reports(media_id);
CREATE INDEX reports_comment_idx ON reports(comment_id);
