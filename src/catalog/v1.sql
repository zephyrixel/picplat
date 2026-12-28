-- v1 fixture, including the image-only release's two subsequent ALTERs.
PRAGMA user_version=1;
CREATE TABLE blobs (
    sha256 TEXT PRIMARY KEY, storage_key TEXT NOT NULL UNIQUE,
    size INTEGER NOT NULL, content_type TEXT NOT NULL, width INTEGER, height INTEGER
);
CREATE TABLE media (
    id TEXT PRIMARY KEY, blob_id TEXT NOT NULL REFERENCES blobs(sha256),
    display_name TEXT NOT NULL, visibility TEXT NOT NULL DEFAULT 'unlisted' CHECK(visibility IN ('public','unlisted')),
    management_token_hash TEXT, tags TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tags)), created_at TEXT NOT NULL,
    moderation_status TEXT NOT NULL DEFAULT 'approved' CHECK(moderation_status IN ('approved','pending','rejected')),
    legacy_key TEXT UNIQUE
);
CREATE INDEX media_blob ON media(blob_id);
CREATE INDEX public_gallery ON media(created_at,id)
    WHERE visibility='public' AND moderation_status='approved';
CREATE TABLE reports (
    id INTEGER PRIMARY KEY, media_id TEXT NOT NULL, reason TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE multipart_sessions (
    id TEXT PRIMARY KEY, session TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
ALTER TABLE blobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'image' CHECK(kind IN ('image','video','audio'));
ALTER TABLE blobs ADD COLUMN duration REAL;
