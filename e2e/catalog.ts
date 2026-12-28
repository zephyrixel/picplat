// Only test setup and assertions that cannot be made through the HTTP API
// depend on the on-disk schema. Close each connection before restarting the app.
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'

export const legacyKey = 'users/3/2026/12/26/16c55a85-ec9f-4782-991d-90c43823f15d-beach.png'
export const legacyRenamed = '2026/12/25/c9843142-f4bf-4baf-950b-66b65ce95bf5-day.png'

export function seedLegacy(catalog: string) {
  using db = new DatabaseSync(catalog)
  db.exec(`
    CREATE TABLE media (key TEXT PRIMARY KEY, filename TEXT, uploaded_at TEXT, moderation_status TEXT);
    CREATE TABLE tags (id INTEGER PRIMARY KEY, name TEXT);
    CREATE TABLE media_tags (media_key TEXT REFERENCES media(key), tag_id INTEGER REFERENCES tags(id));
    CREATE INDEX media_tags_tag_idx ON media_tags(tag_id);
    INSERT INTO media VALUES ('${legacyKey}', '16c55a85-ec9f-4782-991d-90c43823f15d-beach.png', '2026-12-26T12:00:00Z', 'approved');
    INSERT INTO media VALUES ('${legacyRenamed}', '手动改名.png', '2026-12-25T12:00:00Z', 'approved');
    INSERT INTO media VALUES ('blocked.png', 'blocked.png', '2026-12-26T12:00:00Z', 'rejected');
    INSERT INTO tags VALUES (1, '海');
    INSERT INTO media_tags VALUES ('${legacyRenamed}',1);
  `)
}

export function seedV1(catalog: string, manifest: string) {
  using db = new DatabaseSync(catalog)
  const { blob, id, display_name, visibility, management_token_hash, tags, created_at, moderation_status } =
    JSON.parse(manifest)
  db.exec(readFileSync('src/catalog/v1.sql', 'utf8'))
  db.prepare('INSERT INTO blobs VALUES(?,?,?,?,?,?,?,?)').run(
    blob.sha256, blob.key, blob.size, blob.content_type, blob.width, blob.height, blob.kind, blob.duration,
  )
  db.prepare('INSERT INTO media VALUES(?,?,?,?,?,?,?,?,NULL)').run(
    id, blob.sha256, display_name, visibility, management_token_hash, JSON.stringify(tags), created_at, moderation_status,
  )
  db.prepare("INSERT INTO reports(media_id,reason) VALUES(?,'live'),('removed','orphan')").run(id)
}

export function seedOrphan(catalog: string, key: string) {
  using db = new DatabaseSync(catalog)
  db.prepare('INSERT INTO blobs(sha256,storage_key,size,content_type) VALUES(?,?,?,?)').run(
    createHash('sha256').update('unused').digest(), key, 12, 'image/png',
  )
}

export function reports(catalog: string) {
  using db = new DatabaseSync(catalog, { readOnly: true })
  return db.prepare('SELECT media_id, reason FROM reports ORDER BY id').all()
}

export function legacyMedia(catalog: string, key: string) {
  using db = new DatabaseSync(catalog, { readOnly: true })
  const { id, display_name, visibility, management_token_hash, created_at, tags } =
    db.prepare('SELECT * FROM media_details WHERE legacy_key=?').get(key)!
  return { id, display_name, visibility, management_token_hash, created_at, tags: JSON.parse(String(tags)) }
}

export function catalogInfo(catalog: string) {
  using db = new DatabaseSync(catalog, { readOnly: true })
  return {
    version: db.prepare('PRAGMA user_version').get()?.user_version,
    autoVacuum: db.prepare('PRAGMA auto_vacuum').get()?.auto_vacuum,
    foreignKeyErrors: db.prepare('PRAGMA foreign_key_check').all(),
    media: db.prepare('SELECT count(*) AS n FROM media').get()?.n,
    blobs: db.prepare('SELECT count(*) AS n FROM blobs').get()?.n,
    tags: db.prepare('SELECT count(*) AS n FROM tags').get()?.n,
    hasLegacyTable: !!db.prepare("SELECT name FROM sqlite_schema WHERE name='legacy_media'").get(),
  }
}

export function expireDirectTickets(catalog: string) {
  using db = new DatabaseSync(catalog)
  db.exec('UPDATE direct_uploads SET expires=0')
}
