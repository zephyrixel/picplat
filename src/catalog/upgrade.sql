INSERT INTO blobs(sha256,storage_key,size,content_type,width,height,kind,duration)
SELECT unhex(sha256),storage_key,size,content_type,width,height,kind,duration FROM old_blobs;
-- An invalid non-NULL hash must fail the CHECK and roll back the upgrade,
-- not turn into a NULL management token and lock out the uploader.
INSERT INTO media(id,blob_id,display_name,visibility,management_token_hash,created_at,moderation_status,legacy_key)
SELECT m.id,(SELECT seq FROM blobs WHERE sha256=unhex(m.blob_id)),m.display_name,m.visibility,
       coalesce(unhex(m.management_token_hash),m.management_token_hash),m.created_at,m.moderation_status,m.legacy_key
FROM old_media m;

INSERT INTO tags(name)
SELECT DISTINCT j.value FROM old_media m, json_each(m.tags) j;
INSERT INTO media_tags(media_id,tag_id,position)
SELECT m.seq,t.id,j.key FROM old_media o
JOIN media m ON m.id=o.id
CROSS JOIN json_each(o.tags) j
JOIN tags t ON t.name=j.value
ON CONFLICT(tag_id,media_id) DO NOTHING;
INSERT INTO gallery_search(rowid,text) SELECT seq,text FROM gallery_documents;

-- v1 had no FK. Do not copy reports of media that was already removed.
INSERT INTO reports(id,media_id,reason,created_at)
SELECT r.id,r.media_id,r.reason,r.created_at
FROM old_reports r JOIN media m ON m.id=r.media_id;
DROP TABLE old_reports;
DROP TABLE old_media;
DROP TABLE old_blobs;
