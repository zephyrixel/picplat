-- Public IDs remain stable. Small integer keys keep the internal joins and
-- both directions of the tag index compact, even after VACUUM.
CREATE TABLE blobs (
    seq INTEGER PRIMARY KEY,
    sha256 BLOB NOT NULL UNIQUE CHECK(typeof(sha256)='blob' AND length(sha256)=32),
    storage_key TEXT NOT NULL UNIQUE,
    size INTEGER NOT NULL CHECK(size >= 0),
    content_type TEXT NOT NULL,
    width INTEGER CHECK(width > 0),
    height INTEGER CHECK(height > 0),
    kind TEXT NOT NULL DEFAULT 'image' CHECK(kind IN ('image','video','audio')),
    duration REAL CHECK(duration >= 0)
);
CREATE TABLE media (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    blob_id INTEGER NOT NULL REFERENCES blobs(seq),
    display_name TEXT NOT NULL CHECK(length(display_name) > 0),
    visibility TEXT NOT NULL DEFAULT 'unlisted' CHECK(visibility IN ('public','unlisted')),
    management_token_hash BLOB CHECK(management_token_hash IS NULL OR
        (typeof(management_token_hash)='blob' AND length(management_token_hash)=32)),
    created_at TEXT NOT NULL,
    moderation_status TEXT NOT NULL DEFAULT 'approved'
        CHECK(moderation_status IN ('approved','pending','rejected')),
    legacy_key TEXT
);
CREATE UNIQUE INDEX media_legacy_idx ON media(legacy_key) WHERE legacy_key IS NOT NULL;
CREATE INDEX media_blob_idx ON media(blob_id);
CREATE INDEX media_gallery_idx ON media(created_at DESC, id DESC)
    WHERE visibility='public' AND moderation_status='approved';
CREATE INDEX blobs_size_idx ON blobs(size DESC);

CREATE TABLE tags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE CHECK(length(name) > 0)
);
CREATE TABLE media_tags (
    media_id INTEGER NOT NULL REFERENCES media(seq) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id),
    position INTEGER NOT NULL,
    PRIMARY KEY(media_id, position)
) WITHOUT ROWID;
CREATE UNIQUE INDEX media_tags_tag_idx ON media_tags(tag_id, media_id);
CREATE TRIGGER prune_tag AFTER DELETE ON media_tags
BEGIN
    DELETE FROM tags WHERE id=OLD.tag_id
        AND NOT EXISTS (SELECT 1 FROM media_tags WHERE tag_id=OLD.tag_id);
END;

-- The application and recovery manifests use lowercase hexadecimal. Keep
-- hashes binary on disk, and keep the column order in sync with blob_row.
CREATE VIEW blob_details AS
SELECT lower(hex(sha256)) AS sha256, storage_key, size, content_type,
       width, height, kind, duration, seq FROM blobs;

CREATE VIEW media_details AS
SELECT m.id, m.display_name, m.visibility,
       (SELECT json_group_array(name) FROM
            (SELECT t.name FROM media_tags mt JOIN tags t ON t.id=mt.tag_id
             WHERE mt.media_id=m.seq ORDER BY mt.position)) AS tags,
       CASE WHEN m.management_token_hash IS NOT NULL THEN lower(hex(m.management_token_hash)) END
           AS management_token_hash,
       m.created_at, m.moderation_status, m.legacy_key,
       b.*, m.seq AS media_seq
FROM media m JOIN blob_details b ON b.seq=m.blob_id;

-- Only searchable rows get postings. No second copy of names or tag text.
CREATE VIRTUAL TABLE gallery_search USING fts5(
    text, tokenize='trigram case_sensitive 1', content='', contentless_delete=1
);
CREATE VIEW gallery_documents AS
SELECT m.seq, lower(m.display_name || char(10) || coalesce((
        SELECT group_concat(t.name, char(10))
        FROM media_tags mt JOIN tags t ON t.id=mt.tag_id WHERE mt.media_id=m.seq
    ), '')) AS text
FROM media m WHERE visibility='public' AND moderation_status='approved';
CREATE TRIGGER prune_document AFTER DELETE ON media
WHEN OLD.visibility='public' AND OLD.moderation_status='approved'
BEGIN
    DELETE FROM gallery_search WHERE rowid=OLD.seq;
END;

CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    media_id TEXT NOT NULL REFERENCES media(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK(length(reason) > 0),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX reports_media_idx ON reports(media_id);
CREATE TABLE IF NOT EXISTS multipart_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    session TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS multipart_created_idx ON multipart_sessions(created_at,id);

-- A database may be opened without storage, or while an import is incomplete.
CREATE TABLE catalog_state (name TEXT PRIMARY KEY) WITHOUT ROWID;
