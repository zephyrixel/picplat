import { rm } from 'node:fs/promises'
import { catalogInfo, legacyKey, legacyMedia, legacyRenamed } from './catalog'
import { bucket, expect, test } from './fixtures'

test.use({ mode: 'admin', legacy: true })

test('old links, names, tags and moderation survive one-time migration and rebuild', async ({ request, site }) => {
  const media = legacyMedia(site.catalog, legacyKey)
  expect(media.display_name).toBe('beach.png')
  expect(media.visibility).toBe('unlisted')
  expect(media.management_token_hash).toBeNull()
  const renamed = legacyMedia(site.catalog, legacyRenamed)
  expect(renamed.display_name).toBe('手动改名.png')
  expect(renamed.tags).toEqual(['海'])
  expect(renamed.created_at).toBe('2026-12-25T12:00:00Z')
  expect(catalogInfo(site.catalog)).toMatchObject({ media: 4, blobs: 1, hasLegacyTable: false })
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
