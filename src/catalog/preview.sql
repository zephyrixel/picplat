-- v6. Preview generation is a catalog-owned state machine. The queue remains
-- an implementation detail and can be rebuilt without changing this state.
ALTER TABLE blobs ADD COLUMN preview_state TEXT NOT NULL DEFAULT 'missing'
    CHECK(preview_state IN ('missing','pending','ready','failed'));
UPDATE blobs SET preview_state='ready' WHERE preview_hash IS NOT NULL;
DROP VIEW blob_details;
CREATE VIEW blob_details AS
SELECT lower(hex(sha256)) AS sha256, storage_key, size, content_type,
       width, height, kind, duration, seq, preview_hash, preview_state FROM blobs;
