-- v5. The browser-generated thumbnail is an immutable blob attribute.
ALTER TABLE blobs ADD COLUMN preview_hash TEXT;
DROP VIEW blob_details;
CREATE VIEW blob_details AS
SELECT lower(hex(sha256)) AS sha256, storage_key, size, content_type,
       width, height, kind, duration, seq, preview_hash FROM blobs;

-- Keep closed tickets until the URLs have expired, so a late PUT after
-- validation failure or last-reference deletion is also collected.
CREATE TABLE direct_uploads (
    id TEXT PRIMARY KEY NOT NULL,
    hash TEXT NOT NULL,
    reserved INTEGER NOT NULL CHECK(reserved >= 0),
    expires INTEGER NOT NULL,
    session TEXT NOT NULL
);
CREATE INDEX direct_expiry ON direct_uploads(expires,id);
CREATE INDEX direct_hash ON direct_uploads(hash);
