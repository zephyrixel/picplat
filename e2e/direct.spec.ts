import { createHash } from 'node:crypto'
import { readFile, rm } from 'node:fs/promises'
import { crc32 } from 'node:zlib'
import type { Page } from '@playwright/test'
import type { UploadReceipt } from '../web/src/types'
import { bucket, expect, image, test } from './fixtures'
import { storedReceipt } from './upload'
import { expireDirectTickets } from './catalog'

test.use({ settings: { S3_DIRECT_UPLOAD: 'true' } })

const hash = (bytes: Buffer) => createHash('sha256').update(bytes).digest('hex')
function withExif(png: Buffer) {
  const chunk = Buffer.from('000000066558496649492a00000000000000', 'hex')
  chunk.writeUInt32BE(crc32(chunk.subarray(4, -4)), chunk.length - 4)
  return Buffer.concat([png.subarray(0, 33), chunk, png.subarray(33)])
}

async function upload(page: Page, file: string | { name: string; mimeType: string; buffer: Buffer }, instant = false) {
  await page.locator('input[type=file]').setInputFiles(file)
  const reply = page.waitForResponse('**/api/upload/' + (instant ? 'prepare' : 'finalize'), { timeout: 10000 })
  await page.getByRole('button', { name: 'Start upload' }).click()
  const response = await reply
  expect(response.status(), await response.text()).toEqual(200)
  const result = await response.json()
  return (instant ? result.receipt : result) as UploadReceipt
}

test('browser PUTs sanitized original and WebP once, instant reuse and rebuild keep both links', async ({
  site,
  page,
  request,
}) => {
  const bytes = await readFile(image)
  const key = 'blobs/' + hash(bytes)
  const operations: string[] = []
  site.s3!.httpServer!.on('request', (req) => {
    if (req.url?.startsWith('/pictures/' + key))
      operations.push([req.method, req.headers.range].filter(Boolean).join(' '))
  })
  const puts: string[] = []
  const posts: string[] = []
  page.on('request', (req) => {
    if (req.method() === 'PUT') puts.push(req.url())
    if (req.method() === 'POST') posts.push(new URL(req.url()).pathname)
  })
  await page.goto('/')
  const { media, management_token } = await upload(page, {
    name: 'photo.jpg',
    mimeType: 'image/jpeg',
    buffer: withExif(bytes),
  })
  expect(media).toMatchObject({
    content_type: 'image/png',
    width: 192,
    height: 192,
    size: bytes.length,
    visibility: 'unlisted',
  })
  expect(media.thumbnail_url).toBeTruthy()
  expect(puts).toHaveLength(2)
  for (const url of puts) {
    expect(new URL(url).origin).toBe(site.s3!.endpoint)
    const params = new URL(url).searchParams
    expect(params.get('X-Amz-SignedHeaders')?.split(';')).toEqual(
      expect.arrayContaining(['content-type', 'content-length', 'if-none-match', 'x-amz-checksum-sha256']),
    )
    expect(Number(params.get('X-Amz-Expires'))).toBeLessThanOrEqual(900)
  }
  expect(posts).toEqual(['/api/upload/prepare', '/api/upload/finalize'])
  expect(operations.filter((op) => op !== 'OPTIONS')).toEqual(['PUT', 'HEAD', 'GET bytes=0-31'])
  expect((await site.s3!.getObjects(bucket, { prefix: key, bodies: true }))[0].body).toEqual(bytes)
  await expect.poll(() => storedReceipt(page, media.id)).toMatchObject({ management_token })
  const second = await upload(page, image, true)
  expect(second.media.id).not.toEqual(media.id)
  expect(second.management_token).not.toEqual(management_token)
  expect(puts).toHaveLength(2)
  await site.restart(() => rm(site.catalog))
  const thumb = await request.get(media.thumbnail_url!)
  expect(thumb.headers()['content-type']).toBe('image/webp')
  expect((await thumb.body()).subarray(8, 12).toString()).toBe('WEBP')
  const range = await request.get(second.media.url, { headers: { Range: 'bytes=2-8' } })
  expect(range.status()).toBe(206)
  expect(await range.body()).toEqual(bytes.subarray(2, 9))
})

for (const path of ['src/testdata/covered.mp3', 'e2e/fixtures/clip.mp4']) {
  test('browser generates and sends a preview for ' + path, async ({ site, page, request }) => {
    await page.goto('/')
    const { media } = await upload(page, path)
    expect(media.thumbnail_url).toBeTruthy()
    expect((await request.get(media.thumbnail_url!)).status()).toBe(200)
    const thumbs = await site.s3!.getObjects(bucket, { prefix: '_thumbs/blobs/' })
    expect(thumbs).toHaveLength(1)
  })
}

test('large upload uses checksum-bound UploadPart URLs and creates no staging object', async ({
  site,
  page,
  request,
}) => {
  const chunk = 8 * 1024 * 1024
  const bytes = Buffer.concat([await readFile(image), Buffer.alloc(chunk)])
  const parts: URL[] = []
  page.on('request', (req) => {
    const url = new URL(req.url())
    if (req.method() === 'PUT' && url.searchParams.has('partNumber')) parts.push(url)
  })
  await page.goto('/')
  const { media } = await upload(page, { name: 'large.png', mimeType: 'image/png', buffer: bytes })
  expect(parts.map((p) => p.searchParams.get('partNumber'))).toEqual(['1', '2'])
  for (const part of parts)
    expect(part.searchParams.get('X-Amz-SignedHeaders')?.split(';')).toEqual(
      expect.arrayContaining(['content-type', 'content-length', 'x-amz-checksum-sha256']),
    )
  expect(media.size).toBe(bytes.length)
  expect(await site.s3!.getObjects(bucket, { prefix: '_staging/' })).toHaveLength(0)
  const end = await request.get(media.url, { headers: { range: 'bytes=8388608-' } })
  expect(await end.body()).toEqual(bytes.subarray(chunk))
})

test('the private bucket enforces the signed type, length and digest, including conditional writes', async ({
  site,
  request,
}) => {
  const bytes = await readFile(image)
  const { puts, upload_id } = await (
    await request.post('/api/upload/prepare', {
      data: { display_name: 'proof.png', sha256: hash(bytes), content_type: 'image/png', size: bytes.length },
    })
  ).json()
  const { url, headers } = puts[0]
  expect(
    (await request.put(url, { headers: { ...headers, 'content-type': 'image/jpeg' }, data: bytes })).status(),
  ).toBe(403)
  expect((await request.put(url, { headers, data: bytes.subarray(1) })).status()).toBe(403)
  expect((await request.put(url, { headers, data: Buffer.alloc(bytes.length) })).status()).toBe(400)
  expect(await site.s3!.getObjects(bucket, { prefix: 'blobs/' })).toHaveLength(0)
  expect((await request.put(url, { headers, data: bytes })).status()).toBe(200)
  expect((await request.put(url, { headers, data: bytes })).status()).toBe(412)
  const finish = () => request.post('/api/upload/finalize', { data: { upload_id } })
  expect((await finish()).status()).toBe(200)
  expect((await finish()).status()).toBe(404)
})

test('mismatched media header removes the original and releases the ticket', async ({ site, request }) => {
  const bytes = Buffer.alloc(200, 0x20)
  const { puts, upload_id } = await (
    await request.post('/api/upload/prepare', {
      data: { display_name: 'fake.png', sha256: hash(bytes), content_type: 'image/png', size: bytes.length },
    })
  ).json()
  const { url, headers } = puts[0]
  expect((await request.put(url, { headers, data: bytes })).status()).toBe(200)
  expect((await request.post('/api/upload/finalize', { data: { upload_id } })).status()).toBe(415)
  expect(await site.s3!.getObjects(bucket, { prefix: 'blobs/' })).toHaveLength(0)
})

test('reload resumes a direct multipart upload from S3 ListParts', async ({ page, site }) => {
  await page.goto('/')
  const bytes = Buffer.concat([await readFile(image), Buffer.alloc(8 * 1024 * 1024)])
  const seen: string[] = []
  page.on('request', (req) => {
    const part = new URL(req.url()).searchParams.get('partNumber')
    if (part && req.method() === 'PUT') seen.push(part)
  })
  await page.route(
    (url) => url.searchParams.get('partNumber') === '2',
    (route) => route.abort(),
    { times: 1 },
  )
  await page.locator('input[type=file]').setInputFiles({ name: 'again.png', mimeType: 'image/png', buffer: bytes })
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.locator('.queue')).toContainText('Cannot connect to the server')
  await site.restart()
  await page.reload()
  const finished = page.waitForResponse('**/api/upload/finalize')
  await page.getByRole('button', { name: 'Retry' }).click()
  expect((await finished).status()).toBe(200)
  expect(seen).toEqual(['1', '2', '2'])
})

test('JPEG APP1 and padded WebP EXIF removal preserve the encoded image bytes', async ({ page, site }) => {
  await page.goto('/')
  const encoded = await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.width = 70
    canvas.height = 50
    const ctx = canvas.getContext('2d')!
    ctx.fillStyle = 'orange'
    ctx.fillRect(0, 0, 65, 45)
    return ['image/jpeg', 'image/webp'].map((type) => canvas.toDataURL(type).split(',')[1])
  })
  const [jpg, webp] = encoded.map((value) => Buffer.from(value, 'base64'))
  const app1 = Buffer.from('ffe1000c45786966000049492a00', 'hex')
  const jpeg = Buffer.concat([jpg.subarray(0, 2), app1, jpg.subarray(2)])
  expect(webp.subarray(12, 16).toString()).toBe('VP8X')
  const extra = Buffer.from('455849460300000001020300', 'hex')
  const riff = Buffer.concat([webp, extra])
  riff[20] |= 0x08
  riff.writeUInt32LE(riff.length - 8, 4)
  for (const [mimeType, original, buffer] of [
    ['image/jpeg', jpg, jpeg],
    ['image/webp', webp, riff],
  ] as const) {
    const { media } = await upload(page, { name: 'sanitized.' + mimeType.slice(6), mimeType, buffer })
    expect(media.size).toBe(original.length)
    expect(media).toMatchObject({ width: 70, height: 50 })
    const [stored] = await site.s3!.getObjects(bucket, { prefix: 'blobs/' + hash(original), bodies: true })
    expect(stored.body).toEqual(original)
  }
})

test('concurrent identical queue entries publish separate receipts with one original PUT', async ({ page, site }) => {
  const original = await readFile(image)
  const puts: string[] = []
  site.s3!.httpServer!.on('request', (req) => {
    if (req.method === 'PUT' && req.url?.startsWith('/pictures/blobs/')) puts.push(req.url)
  })
  await page.goto('/')
  await page
    .locator('input[type=file]')
    .setInputFiles(['one.png', 'two.png'].map((name) => ({ name, mimeType: 'image/png', buffer: original })))
  const first = page.waitForResponse('**/api/upload/finalize')
  const second = page.waitForResponse(
    async (response) => response.url().endsWith('/upload/prepare') && Boolean((await response.json()).receipt),
  )
  await page.getByRole('button', { name: 'Start upload' }).click()
  const a = await (await first).json()
  const { receipt: b } = await (await second).json()
  expect(a.media.id).not.toEqual(b.media.id)
  expect(a.management_token).not.toEqual(b.management_token)
  expect(puts).toHaveLength(1)
})

test('startup removes abandoned direct objects and aborts unfinished S3 multipart uploads', async ({
  request,
  site,
}) => {
  const png = await readFile(image)
  const prepare = async (body: Buffer, parts: string[]) => {
    const reply = await request.post('/api/upload/prepare', {
      data: { display_name: 'abandoned.png', content_type: 'image/png', sha256: hash(body), size: body.length, parts },
    })
    expect(reply.status()).toBe(200)
    return reply.json()
  }
  const { puts } = await prepare(png, [])
  expect((await request.put(puts[0].url, { headers: puts[0].headers, data: png })).status()).toBe(200)
  const chunk = Buffer.alloc(8 * 1024 * 1024)
  const large = await prepare(Buffer.concat([chunk, png]), [hash(chunk), hash(png)])
  const firstPart = new URL(large.puts[0].url)
  const completed = (matches: (url: URL) => boolean) =>
    new Promise<number>((resolve) => {
      site.s3!.httpServer!.on('request', (req, res) => {
        if (req.method === 'DELETE' && matches(new URL(req.url!, site.s3!.endpoint!))) {
          res.once('finish', () => resolve(res.statusCode))
        }
      })
    })
  const deleted = completed((url) => url.pathname === new URL(puts[0].url).pathname)
  const aborted = completed((url) => url.searchParams.get('uploadId') === firstPart.searchParams.get('uploadId'))
  await site.restart(async () => expireDirectTickets(site.catalog))
  expect(await deleted).toBe(204)
  expect(await aborted).toBe(204)
  expect(await site.s3!.getObjects(bucket, { prefix: 'blobs/' })).toHaveLength(0)
})
