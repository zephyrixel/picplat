import { rm } from 'node:fs/promises'
import { DatabaseSync } from 'node:sqlite'
import { bucket, expect, legacyKey, legacyRenamed, test } from './fixtures'

test.use({ mode: 'admin', legacy: true })

test('old links, names, tags and moderation survive one-time migration and rebuild', async ({ request, site }) => {
  const db = new DatabaseSync(site.catalog, { readOnly: true })
  const media = db.prepare('SELECT * FROM media WHERE legacy_key=?').get(legacyKey)!
  expect(media.display_name).toBe('beach.png')
  expect(media.visibility).toBe('unlisted')
  expect(media.management_token_hash).toBeNull()
  const renamed = db.prepare('SELECT * FROM media WHERE legacy_key=?').get(legacyRenamed)!
  expect(renamed.display_name).toBe('手动改名.png')
  expect(db.prepare(
    'SELECT t.name FROM media_tags mt JOIN tags t ON t.id=mt.tag_id WHERE mt.media_id=? ORDER BY mt.position',
  ).all(renamed.seq)).toEqual([{ name: '海' }])
  expect(renamed.created_at).toBe('2026-12-25T12:00:00Z')
  expect(db.prepare('SELECT count(*) AS n FROM media').get()?.n).toBe(4)
  expect(db.prepare('SELECT count(*) AS n FROM blobs').get()?.n).toBe(1)
  expect(db.prepare("SELECT name FROM sqlite_schema WHERE name='legacy_media'").get()).toBeUndefined()
  db.close()
  for (const key of [legacyKey, legacyRenamed, 'older.png']) {
    expect((await request.get('/i/' + key)).status()).toBe(200)
    expect((await request.get('/v/' + key + '?w=24')).status()).toBe(200)
  }
  for (const url of ['/i/blocked.png', '/v/blocked.png', '/i/_thumbs/blocked.png.webp', '/i/_index/sha256/not-media']) {
    expect((await request.get(url)).status()).toBe(404)
  }
  expect((await (await request.get('/api/media?tag=海')).json()).items).toEqual([])
  expect((await request.get('/i/' + legacyKey)).headers()['content-disposition']).toBe(
    "inline; filename*=UTF-8''beach.png",
  )
  expect(
    (await request.delete('/api/admin/media/' + media.id, { headers: { 'x-admin-token': site.adminToken } })).status(),
  ).toBe(204)
  await site.restart()
  expect((await request.get('/i/' + legacyKey)).status()).toBe(404)
  await site.restart(() => rm(site.catalog))
  expect((await request.get('/i/' + legacyKey)).status()).toBe(404)
  expect((await request.get('/i/' + legacyRenamed)).status()).toBe(200)
  expect(await (await request.get('/api/media/' + renamed.id)).json()).toMatchObject({
    display_name: '手动改名.png',
    tags: ['海'],
  })
  expect(await site.s3!.getObjects(bucket, { prefix: '_blobs/' })).toHaveLength(1)
})
