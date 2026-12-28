import { createHash, randomUUID } from 'node:crypto'
import { readFile, rm } from 'node:fs/promises'
import { DatabaseSync } from 'node:sqlite'
import { crc32 } from 'node:zlib'
import { bucket, expect, image, test } from './fixtures'
import { postImage, storedReceipt } from './upload'

test('default upload is local to the browser and never added to the public gallery', async ({ page, request }) => {
  await page.goto('/')
  await page.locator('input[type=file]').setInputFiles(image)
  await expect(page.getByLabel('Show in public gallery')).not.toBeChecked()
  const response = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const receipt = await (await response).json()
  expect(receipt.media.visibility).toBe('unlisted')
  await expect(page.locator('.queue').getByRole('link', { name: /\/i\// })).toHaveAttribute('href', receipt.media.url)
  await expect(page.getByRole('article')).toHaveCount(0)
  await page.reload()
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  expect(await storedReceipt(page, receipt.media.id)).toEqual(receipt)
  expect(
    await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('picplat-media:'))),
  ).toEqual([])
  await page.getByRole('navigation').getByText('My uploads').click()
  const local = page.getByRole('article')
  await expect(local).toContainText(receipt.media.display_name)
  await expect(local).toContainText('Unlisted')
  await expect(local.getByRole('link')).toHaveAttribute('href', receipt.media.url)
  await page.reload()
  await expect(local).toContainText(receipt.media.display_name)
  await expect(local.getByRole('time')).toHaveAttribute('datetime', receipt.media.created_at)
  await page.getByRole('navigation').getByText('Public gallery').click()
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  await expect(page.getByRole('article')).toHaveCount(0)
  expect((await request.get('/api/media/' + receipt.media.id)).status()).toBe(200)
  expect((await request.get(receipt.media.url)).status()).toBe(200)
  await expect((await request.get('/metrics')).text()).resolves.not.toContain(receipt.media.id)
})

test('unlisted has direct access, secret-scoped edits and no public search footprint', async ({ request, site }) => {
  const name = randomUUID() + '-日落 🐚.jpg'
  const { media, management_token } = await postImage(request, name, { tags: '["沙滩","Coast"]' })
  expect(media).toMatchObject({
    visibility: 'unlisted',
    display_name: name,
    tags: ['沙滩', 'Coast'],
    content_type: 'image/png',
  })
  expect(media.id).toMatch(/^[0-9a-f-]{36}$/)
  const path = '/api/media/' + media.id
  const list = async (query = '') => (await (await request.get('/api/media' + query)).json()).items
  for (const query of ['', '?q=日落', '?q=Coast', '?tag=沙滩', '?q=' + media.id]) expect(await list(query)).toEqual([])
  const get = await (await request.get(path)).json()
  expect(get).not.toHaveProperty('management_token')
  expect(get).not.toHaveProperty('management_token_hash')
  expect(get).not.toHaveProperty('key')
  expect(get).not.toHaveProperty('blob_id')
  expect(get.display_name).toBe(name)
  const download = await request.get(media.download_url)
  expect(download.headers()['content-disposition']).toBe("attachment; filename*=UTF-8''" + encodeURIComponent(name))
  expect((await request.get(media.url + '.png')).status()).toBe(200)
  expect((await request.get(media.variant_url!)).status()).toBe(200)
  const data = { visibility: 'public', display_name: '放/晴\\.png\n', tags: ['风景', 'Summer', 'Summer'] }
  for (const token of ['', 'incorrect']) {
    expect((await request.patch(path, { headers: { 'x-management-token': token }, data })).status()).toBe(403)
  }
  const headers = { 'x-management-token': management_token }
  const updated = await request.patch(path, { headers, data })
  expect(updated.status()).toBe(200)
  expect(await updated.json()).toMatchObject({
    display_name: '放晴.png',
    visibility: 'public',
    tags: ['风景', 'Summer'],
  })
  for (const query of ['', '?q=晴', '?q=summer', '?tag=风景']) {
    const items = await list(query)
    expect(items.map((m: { id: string }) => m.id)).toEqual([media.id])
    expect(JSON.stringify(items)).not.toContain('management_token')
  }
  expect(await list('?tag=Coast')).toEqual([])
  expect((await request.patch(path, { headers, data: { visibility: 'unlisted' } })).status()).toBe(200)
  expect(await list('?tag=风景')).toEqual([])
  const manifests = await site.s3!.getObjects(bucket, { prefix: '_media/', bodies: true })
  const record = manifests.find((o) => o.key === `_media/${media.id}.json`)!
  expect(Buffer.from(record.metadata['display-name'], 'base64url').toString()).toBe('放晴.png')
  expect(record.body!.toString()).not.toContain(management_token)
  expect(JSON.parse(record.body!.toString()).management_token_hash).toBe(
    createHash('sha256').update(management_token).digest('hex'),
  )
  for (const key of [record.key, '_media/.initialized', JSON.parse(record.body!.toString()).blob.key]) {
    expect((await request.get('/i/' + key)).status()).toBe(404)
  }
  expect((await request.post(path + '/report', { data: { reason: 'copyright' } })).status()).toBe(201)
  const db = new DatabaseSync(site.catalog, { readOnly: true })
  expect(db.prepare('SELECT reason FROM reports WHERE media_id=?').get(media.id)?.reason).toBe('copyright')
  db.close()
  expect((await request.get(media.url)).status()).toBe(200)
  expect((await request.delete(path, { headers })).status()).toBe(204)
  expect((await request.get(media.url)).status()).toBe(404)
})

test('receipt tokens delete one media reference and reclaim the final shared blob', async ({ request, site }) => {
  const first = await postImage(request, 'first.png')
  const second = await postImage(request, 'second.png')
  expect(await site.s3!.getObjects(bucket, { prefix: '_blobs/' })).toHaveLength(1)
  expect((await request.get(first.media.variant_url!)).status()).toBe(200)

  expect((await request.delete('/api/media/' + first.media.id)).status()).toBe(403)
  expect(
    (
      await request.delete('/api/media/' + first.media.id, {
        headers: { 'x-management-token': first.management_token },
      })
    ).status(),
  ).toBe(204)
  for (const url of [first.media.url, first.media.variant_url!]) expect((await request.get(url)).status()).toBe(404)
  expect((await request.get(second.media.url)).status()).toBe(200)
  expect(await site.s3!.getObjects(bucket, { prefix: '_blobs/' })).toHaveLength(1)

  expect(
    (
      await request.delete('/api/media/' + second.media.id, {
        headers: { 'x-management-token': second.management_token },
      })
    ).status(),
  ).toBe(204)
  expect((await request.get(second.media.url)).status()).toBe(404)
  expect(await site.s3!.getObjects(bucket, { prefix: '_blobs/' })).toHaveLength(0)
  expect(await site.s3!.getObjects(bucket, { prefix: '_thumbs/' })).toHaveLength(0)
  expect(await site.s3!.getObjects(bucket, { prefix: '_variants/' })).toHaveLength(0)
})

test.describe('takedown and recovery', () => {
  test.use({ mode: 'admin' })
  test('parallel uploads and instant reuse share bytes only, survives a catalog rebuild', async ({ request, site }) => {
    const [a, b] = await Promise.all([
      postImage(request, 'one.png'),
      postImage(request, 'two.png', { visibility: 'public' }),
    ])
    expect(a.media.id).not.toBe(b.media.id)
    expect(a.management_token).not.toBe(b.management_token)
    expect(
      (
        await request.patch('/api/media/' + a.media.id, {
          headers: { 'x-management-token': b.management_token },
          data: { visibility: 'public' },
        })
      ).status(),
    ).toBe(403)
    const data = { source_id: a.media.id, display_name: '新名字.png', tags: ['sea'] }
    expect((await request.post('/api/upload/instant', { data })).status()).toBe(403)
    const headers = { 'x-management-token': a.management_token }
    const c = await (await request.post('/api/upload/instant', { headers, data })).json()
    expect(c.media).toMatchObject({ display_name: '新名字.png', visibility: 'unlisted', tags: ['sea'] })
    expect(new Set([a.media.id, b.media.id, c.media.id]).size).toBe(3)
    expect(new Set([a.management_token, b.management_token, c.management_token]).size).toBe(3)
    const blobs = () => site.s3!.getObjects(bucket, { prefix: '_blobs/', bodies: true })
    const stored = await blobs()
    expect(stored).toHaveLength(1)
    expect(stored[0].key).toBe('_blobs/' + createHash('sha256').update(stored[0].body!).digest('hex') + '.png')
    const path = '/api/admin/media/'
    expect((await request.delete(path + b.media.id, { headers })).status()).toBe(403)
    const takeDown = async (id: string) =>
      expect((await request.delete(path + id, { headers: { 'x-admin-token': site.adminToken } })).status()).toBe(204)
    await takeDown(b.media.id)
    expect((await request.get(b.media.url)).status()).toBe(404)
    expect((await request.get(b.media.variant_url!)).status()).toBe(404)
    expect(await blobs()).toHaveLength(1)
    expect((await request.get(a.media.url)).status()).toBe(200)
    const patch = (display_name: string) =>
      request.patch('/api/media/' + a.media.id, { headers, data: { display_name } })
    expect((await patch('改名.png')).status()).toBe(200)
    await site.restart(() => rm(site.catalog))
    expect((await request.get('/api/media/' + b.media.id)).status()).toBe(404)
    expect((await (await request.get('/api/media/' + a.media.id)).json()).display_name).toBe('改名.png')
    expect((await patch('再次改名.png')).status()).toBe(200)
    expect(await (await request.get('/api/media/' + c.media.id)).json()).toMatchObject({
      display_name: '新名字.png',
      tags: ['sea'],
      visibility: 'unlisted',
    })
    await takeDown(a.media.id)
    expect((await request.get(c.media.variant_url)).status()).toBe(200)
    await takeDown(c.media.id)
    expect(await blobs()).toHaveLength(0)
    for (const prefix of ['_variants/', '_thumbs/'])
      expect(await site.s3!.getObjects(bucket, { prefix })).toHaveLength(0)
  })
})

test.describe('multipart metadata', () => {
  test.use({ settings: { MULTIPART_THRESHOLD_BYTES: '1' } })
  test('validates size and raw hash before publishing sanitized bytes', async ({ request, site }) => {
    const original = await readFile(image)
    // A PNG eXIf chunk between IHDR and IDAT. The transmitted and stored hashes must differ.
    const exif = Buffer.from('eXIfII*\0private GPS marker')
    const length = Buffer.alloc(4)
    length.writeUInt32BE(exif.length - 4)
    const checksum = Buffer.alloc(4)
    checksum.writeUInt32BE(crc32(exif))
    const bytes = Buffer.concat([original.subarray(0, 33), length, exif, checksum, original.subarray(33)])
    const first = await postImage(request, 'before.png')
    const initiate = async (sha256: string) =>
      request.post('/api/upload/multipart', {
        data: { filename: '海上.jpg', visibility: 'public', tags: ['海上'], size: bytes.length, sha256 },
      })
    const expected = createHash('sha256').update(bytes).digest('hex')
    for (const sha of ['0'.repeat(64), expected]) {
      const { upload_id } = await (await initiate(sha)).json()
      const path = '/api/upload/multipart/' + upload_id
      expect((await request.post(path + '/parts/1', { data: bytes.subarray(1) })).status()).toBe(400)
      expect((await request.post(path + '/parts/1', { data: bytes })).status()).toBe(200)
      const complete = await request.post(path + '/complete', { data: {} })
      if (sha !== expected) expect(complete.status()).toBe(400)
      else {
        expect(complete.status()).toBe(200)
        const second = await complete.json()
        expect(second.media).toMatchObject({
          display_name: '海上.jpg',
          tags: ['海上'],
          visibility: 'public',
          content_type: 'image/png',
        })
        expect(second.media.size).toBe(original.length)
        expect((await (await request.get(second.media.url)).body()).equals(original)).toBe(true)
        expect(second.media.id).not.toBe(first.media.id)
        expect(second.management_token).not.toBe(first.management_token)
      }
      expect((await request.get(path)).status()).toBe(404)
      expect(await site.s3!.getObjects(bucket, { prefix: '_staging/' })).toHaveLength(0)
    }
    const objects = await site.s3!.getObjects(bucket, { prefix: '_blobs/', bodies: true })
    expect(objects).toHaveLength(1)
    expect(objects[0].body!.equals(original)).toBe(true)
    expect(objects[0].metadata.sha256).toBe(createHash('sha256').update(original).digest('hex'))
    expect(objects[0].metadata.sha256).not.toBe(expected)
  })
})

test('restart finishes interrupted garbage collection without touching live media', async ({ site, request }) => {
  const { media } = await postImage(request, 'live.png')
  const key = '_blobs/unused.png'
  await site.restart(async () => {
    await site.s3!.putObjects(bucket, [
      { key, body: await readFile(image) },
      { key: '_thumbs/' + key + '.webp', body: 'cached' },
    ])
    const db = new DatabaseSync(site.catalog)
    db.prepare('INSERT INTO blobs(sha256,storage_key,size,content_type) VALUES(?,?,?,?)').run(
      createHash('sha256').update('unused').digest(),
      key,
      12,
      'image/png',
    )
    db.close()
  })
  expect(await site.s3!.getObjects(bucket, { prefix: key })).toHaveLength(0)
  expect(await site.s3!.getObjects(bucket, { prefix: '_thumbs/' + key })).toHaveLength(0)
  expect((await request.get(media.url)).status()).toBe(200)
  const db = new DatabaseSync(site.catalog, { readOnly: true })
  expect(db.prepare('SELECT count(*) AS n FROM blobs').get()?.n).toBe(1)
  db.close()
})

test('an initialized v1 catalog upgrades in place without rescanning the bucket', async ({ request, site }) => {
  const tags = ['风景', 'Sunset', '海']
  const { media, management_token } = await postImage(request, 'beach.png', {
    visibility: 'public',
    tags: JSON.stringify(tags),
  })
  const manifests = await site.s3!.getObjects(bucket, { prefix: '_media/', bodies: true })
  const record = manifests.find((o) => o.key === `_media/${media.id}.json`)!
  const { blob, management_token_hash } = JSON.parse(record.body!.toString())
  await site.restart(async () => {
    await rm(site.catalog)
    const db = new DatabaseSync(site.catalog)
    db.exec(await readFile('src/catalog/v1.sql', 'utf8'))
    db.prepare('INSERT INTO blobs VALUES(?,?,?,?,?,?,?,?)').run(
      blob.sha256, blob.key, blob.size, blob.content_type, blob.width, blob.height, blob.kind, blob.duration,
    )
    db.prepare('INSERT INTO media VALUES(?,?,?,?,?,?,?,?,NULL)').run(
      media.id, blob.sha256, media.display_name, media.visibility, management_token_hash,
      JSON.stringify(tags), media.created_at, 'approved',
    )
    db.prepare("INSERT INTO reports(media_id,reason) VALUES(?,'live'),('removed','orphan')").run(media.id)
    db.close()
    // This is deliberately not a manifest. Neither an initialized upgrade
    // nor a normal restart should read it.
    await site.s3!.putObjects(bucket, [{ key: '_media/out-of-band.json', body: 'invalid' }])
  })
  const path = '/api/media/' + media.id
  const headers = { 'x-management-token': management_token }
  expect(await (await request.get(path)).json()).toMatchObject({ id: media.id, tags })
  expect((await (await request.get('/api/media?q=UNS&tag=海')).json()).items).toHaveLength(1)
  expect((await request.patch(path, { headers, data: { tags: ['Night'] } })).status()).toBe(200)
  await site.restart()
  expect((await (await request.get('/api/media?q=Sunset')).json()).items).toHaveLength(0)
  expect((await (await request.get('/api/media?q=night')).json()).items).toHaveLength(1)
  const db = new DatabaseSync(site.catalog, { readOnly: true })
  expect(db.prepare('PRAGMA user_version').get()?.user_version).toBe(3)
  expect(db.prepare('PRAGMA auto_vacuum').get()?.auto_vacuum).toBe(2)
  expect(db.prepare('PRAGMA foreign_key_check').all()).toEqual([])
  expect(db.prepare('SELECT reason FROM reports').all()).toEqual([{ reason: 'live' }])
  expect((await request.delete(path, { headers })).status()).toBe(204)
  expect(db.prepare('SELECT count(*) AS n FROM reports').get()?.n).toBe(0)
  expect(db.prepare('SELECT count(*) AS n FROM tags').get()?.n).toBe(0)
  db.close()
})

test.describe('statistics retention', () => {
  test.use({ mode: 'admin', settings: { ACCESS_STATS_ENABLED: 'true' } })

  test('deleted media lose their counters while all-time totals survive restart', async ({ request, site }) => {
    const { media, management_token } = await postImage(request, 'counts.png')
    const stats = async (suffix = '') =>
      (await request.get('/api/admin/stats' + suffix, { headers: { 'x-admin-token': site.adminToken } })).json()
    expect((await request.get(media.url)).status()).toBe(200)
    expect((await request.get(media.variant_url!)).status()).toBe(200)
    const query = '?id=' + media.id
    expect(await stats(query)).toMatchObject({ direct: 1, variant: 1, total: 2 })
    expect(
      (await request.delete('/api/media/' + media.id, { headers: { 'x-management-token': management_token } })).status(),
    ).toBe(204)
    await site.restart()
    expect(await stats(query)).toMatchObject({ direct: 0, variant: 0, total: 0 })
    expect(await stats()).toMatchObject({ direct: 1, variant: 1, total: 2 })
  })
})
