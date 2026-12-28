import { readFile } from 'node:fs/promises'
import type { GalleryPage, UploadReceipt } from '../web/src/types'
import { bucket, expect, test } from './fixtures'
import { exportBackup, importBackup, navigate } from './upload'

// Tiny ffmpeg fixtures use a solid color for H.264 and FLV video, and silence for MP3.
test('MP4 and MP3 from the queue to the gallery, player, clipboard and local backup', async ({
  page,
  site,
  browser,
}) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  const picker = page.locator('input[type=file]')
  expect((await picker.getAttribute('accept'))?.split(',')).toEqual(
    expect.arrayContaining([
      'image/*', 'video/*', 'audio/*', '.svg', '.avif', '.mp4', '.mkv', '.ts', '.mp3', '.flac', '.mka',
    ]),
  )
  // A browser may supply no useful MIME for a file selected from disk.
  await picker.setInputFiles([
    { name: 'clip.mp4', mimeType: 'video/mp4', buffer: await readFile('e2e/fixtures/clip.mp4') },
    { name: 'silence.MP3', mimeType: 'application/octet-stream', buffer: await readFile('e2e/fixtures/silence.mp3') },
  ])
  const queue = page.locator('.queue')
  const frame = queue.getByRole('img', { name: 'Video' }).locator('img')
  await expect(frame).toHaveAttribute('src', /^blob:/)
  await frame.evaluate((image: HTMLImageElement) => image.decode())
  await expect(queue.getByRole('img', { name: 'Audio' })).toBeVisible()
  await page.getByRole('switch').check()
  await page.getByRole('button', { name: 'Start upload' }).click()
  const cards = page.getByRole('article')
  await expect(cards).toHaveCount(2)
  const videoCard = cards.filter({ hasText: 'clip.mp4' })
  const audioCard = cards.filter({ hasText: 'silence.MP3' })
  await expect(videoCard.locator('.play-icon')).toBeVisible()
  await expect(audioCard.locator('.music-icon')).toBeVisible()
  await expect(audioCard.locator('img,video')).toHaveCount(0)
  const linkFor = (name: string) => queue.locator('.queue-row').filter({ hasText: name }).getByRole('link').innerText()
  const videoUrl = await linkFor('clip.mp4')
  const audioUrl = await linkFor('silence.MP3')
  await page.getByRole('button', { name: 'Clear queue' }).click()
  const gallery = page.waitForResponse('**/api/media?*')
  await page.reload()
  const { items }: GalleryPage = await (await gallery).json()
  // Posters and durations are optional when the server has no ffmpeg/ffprobe.
  const clip = items.find((item) => item.kind === 'video')!
  const track = items.find((item) => item.kind === 'audio')!
  if (clip.thumbnail_url) await expect(videoCard.locator('img')).toHaveAttribute('src', clip.thumbnail_url)
  if (clip.duration !== null) await expect(videoCard.locator('.media-duration')).toHaveText('0:02')
  if (track.duration !== null) await expect(audioCard.locator('.media-duration')).toHaveText('0:03')
  const filter = page.getByLabel('Media type')
  await filter.selectOption('video')
  await expect(cards).toHaveCount(1)
  await videoCard.getByRole('button', { name: 'clip.mp4' }).click()
  const dialog = page.getByRole('dialog')
  const video = dialog.locator('video[controls]')
  await expect(video).toHaveJSProperty('videoWidth', 160)
  await video.evaluate((element: HTMLVideoElement) => element.play())
  await expect(video).toHaveJSProperty('src', videoUrl)
  await expect(dialog.getByRole('button', { name: /WebP|BBCode|Embed audio/ })).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Embed video' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(`<video src="${videoUrl}" controls></video>`)
  await dialog.getByText('Markdown').click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(`[clip.mp4](${videoUrl})`)
  await page.keyboard.press('Escape')
  await filter.selectOption('audio')
  await expect(cards).toHaveCount(1)
  await audioCard.getByRole('button', { name: 'silence.MP3' }).click()
  const audio = dialog.locator('audio[controls]')
  await expect(dialog.locator('.music-icon')).toBeVisible()
  await expect(audio).toBeVisible()
  const playing = await audio.evaluateHandle(async (element: HTMLAudioElement) => {
    await element.play()
    return element
  })
  await expect(audio).toHaveJSProperty('src', audioUrl)
  await expect(dialog.locator('.share-btn')).toHaveCount(2)
  await dialog.getByRole('button', { name: 'Embed audio' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(`<audio src="${audioUrl}" controls></audio>`)
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  expect(await playing.evaluate((element) => element.paused)).toBe(true)
  await filter.selectOption('image')
  await expect(page.getByText('No matching media')).toBeVisible()
  await filter.selectOption('all')
  await expect(cards).toHaveCount(2)

  await navigate(page, 'My uploads')
  await videoCard.getByLabel('More copy formats').click()
  await videoCard.getByText('Embed video').click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(`<video src="${videoUrl}" controls></video>`)
  const backup = await exportBackup(page)
  const fresh = await browser.newPage({ locale: 'en-US' })
  try {
    await fresh.goto(site.origin + '/#uploads')
    await importBackup(fresh, backup)
    await expect(fresh.getByRole('article')).toHaveCount(2)
    await expect(fresh.getByRole('button', { name: 'clip.mp4' })).toHaveAccessibleDescription(/^Video/)
    await fresh.getByRole('button', { name: 'silence.MP3' }).click()
    await expect(fresh.getByRole('dialog').locator('audio[controls]')).toBeVisible()
  } finally {
    await fresh.close()
  }
})

test('embedded audio art is ready in the local queue, upload receipt, gallery and player', async ({
  page,
  request,
  site,
}) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  const path = 'src/testdata/covered.mp3'
  await page.locator('input[type=file]').setInputFiles(path)
  const local = page.locator('.queue-preview img')
  await expect(local).toHaveAttribute('src', /^blob:/)
  await expect(local).toHaveJSProperty('naturalWidth', 96)
  await page.getByRole('switch').check()
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const { media }: UploadReceipt = await (await uploaded).json()
  const thumb = '/i/' + media.id + '?thumbnail=1'
  expect(media).toMatchObject({ kind: 'audio', thumbnail_url: thumb, width: null, height: null })
  expect(media.variant_url).toBeUndefined()
  expect(await (await request.get(media.url)).body()).toEqual(await readFile(path))
  const cover = await request.get(thumb)
  expect(cover.status()).toBe(200)
  expect(cover.headers()['content-type']).toBe('image/webp')
  const thumbs = await site.s3!.getObjects(bucket, { prefix: '_thumbs/', bodies: true })
  expect(thumbs).toHaveLength(1)
  expect(thumbs[0].key).toMatch(/^_thumbs\/_blobs\/[a-f0-9]{64}\.mp3\.webp$/)
  expect(thumbs[0].body).toEqual(await cover.body())

  const card = page.getByRole('button', { name: 'covered.mp3' })
  await expect(card.locator('img')).toHaveAttribute('src', thumb)
  if (media.duration !== null) await expect(card.locator('.media-duration')).toHaveText('0:03')
  await page.reload()
  await expect(card.locator('img')).toHaveAttribute('src', thumb)
  await card.click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('.audio-preview img')).toHaveAttribute('src', thumb)
  await dialog.locator('img').evaluate((image: HTMLImageElement) => image.decode())
  await expect(dialog.locator('audio[controls]')).toBeVisible()
  await page.keyboard.press('Escape')

  await navigate(page, 'My uploads')
  await page.reload()
  await expect(card.locator('img')).toHaveAttribute('src', thumb)
  if (media.duration !== null) await expect(card.locator('.media-duration')).toHaveText('0:03')
  // A broken poster must never turn the audio URL into an image or stop playback.
  await page.route('**/i/*?thumbnail=1', (route) => route.fulfill({ status: 404 }))
  await page.reload()
  await expect(card.locator('.music-icon')).toBeVisible()
  await card.click()
  await expect(dialog.locator('.music-icon')).toBeVisible()
  await dialog.locator('audio').evaluate((audio: HTMLAudioElement) => audio.play())
})

test.describe('signed media with a public CDN', () => {
  test.use({ mode: 'signed', settings: { PUBLIC_BASE_URL: 'https://cdn.example.org/files' } })

  test('pasted video plays on the app origin and embeds the signed public URL', async ({ page }) => {
    await page.goto('/')
    await expect(page.getByText('The public gallery is empty')).toBeVisible()
    await page.evaluate((bytes) => {
      const data = new DataTransfer()
      data.items.add(new File([new Uint8Array(bytes)], 'pasted.MP4'))
      window.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data }))
    }, Array.from(await readFile('e2e/fixtures/clip.mp4')))
    const response = page.waitForResponse('**/api/upload')
    await page.getByText('Start upload').click()
    const { media }: UploadReceipt = await (await response).json()
    expect(media.url).toMatch(/^https:\/\/cdn\.example\.org\/files\/i\/.+\?exp=\d+&sig=/)
    const queue = page.locator('.queue')
    await queue.getByLabel('More copy formats').click()
    await queue.getByText('Embed video').click()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
      `<video src="${media.url.replaceAll('&', '&amp;')}" controls></video>`,
    )
    await navigate(page, 'My uploads')
    await page.getByRole('button', { name: 'pasted.MP4' }).click()
    const player = page.getByRole('dialog').locator('video')
    await expect(player).toHaveAttribute('src', '/i/' + media.id + new URL(media.url).search)
    await expect(player).toHaveJSProperty('videoWidth', 160)
  })
})

test('unplayable video offers a localized explanation and the original download', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 760 })
  await page.goto('/')
  await page.getByLabel('Language').selectOption('zh')
  await page.locator('input[type=file]').setInputFiles('e2e/fixtures/unsupported.flv')
  await page.getByRole('switch').check()
  await page.getByText('开始上传').click()
  await page.getByRole('article').getByRole('button', { name: 'unsupported.flv' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('status')).toContainText('当前浏览器无法播放')
  await expect(dialog.locator('video')).toHaveCount(0)
  const download = page.waitForEvent('download')
  await dialog.getByRole('link', { name: '下载文件' }).click()
  const file = await download
  expect(file.suggestedFilename()).toBe('unsupported.flv')
  expect(await readFile(await file.path())).toEqual(await readFile('e2e/fixtures/unsupported.flv'))
})
