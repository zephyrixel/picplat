import { readFile } from 'node:fs/promises'
import { expect, image, test } from './fixtures'
import { storedReceipt } from './upload'

test('multipart retry after reload sends only the missing part', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  // Pad a small PNG past the default 8 MiB threshold without a large checked-in fixture.
  const buffer = Buffer.concat([await readFile(image), Buffer.alloc(8 * 1024 * 1024)])
  await page.getByRole('textbox', { name: 'Tags', exact: true }).fill('sky, 云')
  const parts: string[] = []
  page.on('request', (request) => {
    const part = new URL(request.url()).pathname.match(/\/parts\/(\d+)$/)
    if (part) parts.push(part[1])
  })
  await page.route('**/api/upload/multipart/*/parts/2', (route) => route.abort(), { times: 1 })
  await page.locator('input[type=file]').setInputFiles({ name: 'large.png', mimeType: 'image/png', buffer })
  await page.getByLabel('Show in public gallery').check()
  // The first 8 MiB must reach the test bucket before the forced failure.
  const firstPart = page.waitForResponse('**/api/upload/multipart/*/parts/1')
  const secondPart = page.waitForEvent('requestfailed', (req) => req.url().endsWith('/parts/2'))
  await page.getByRole('button', { name: 'Start upload' }).click()
  expect((await firstPart).status()).toBe(200)
  expect((await secondPart).failure()).toBeTruthy()
  await expect(page.locator('.queue')).toContainText('Cannot connect to the server')
  expect(parts).toEqual(['1', '2'])
  const savedFields = await page.evaluate(() => {
    const key = Object.keys(localStorage).find((key) => key.startsWith('picplat-multipart:'))!
    const session = JSON.parse(localStorage.getItem(key)!)
    // Older clients cached chunk sizes and ETags. The server is authoritative.
    localStorage.setItem(key, JSON.stringify({
      ...session,
      chunk_size: 1024,
      parts: [{ part_number: 2, etag: 'stale' }],
    }))
    return Object.keys(session)
  })
  expect(savedFields).toEqual(['upload_id'])
  await page.reload()
  await expect(page.locator('.queue')).toContainText('#sky #云')
  // A transient failure looking up the session must not discard the first part.
  await page.route('**/api/upload/multipart/*', (route) => route.abort(), { times: 1 })
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(page.getByText('Failed to upload large.png')).toBeVisible()
  const completed = page.waitForResponse('**/api/upload/multipart/*/complete')
  await page.getByRole('button', { name: 'Retry' }).click()
  const response = await completed
  expect(response.status()).toBe(200)
  const receipt = await response.json()
  expect(receipt.media).toMatchObject({ display_name: 'large.png', visibility: 'public', tags: ['sky', '云'] })
  expect(receipt.management_token).toBeTruthy()
  expect(parts).toEqual(['1', '2', '2'])
  await expect(page.getByRole('article')).toContainText('large.png')
  expect(await storedReceipt(page, receipt.media.id)).toEqual(receipt)
  await page.reload()
  await expect(page.getByRole('article')).toContainText('large.png')
  await expect(page.locator('.queue')).toHaveCount(0)
  expect(await page.evaluate(() => Object.keys(localStorage).some((key) => key.startsWith('picplat-multipart:')))).toBe(
    false,
  )
})

test('invalid image is rejected and a valid queued file still uploads', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  await page.locator('input[type=file]').setInputFiles([
    { name: 'skip.txt', mimeType: 'text/plain', buffer: Buffer.alloc(10) },
    { name: 'broken.png', mimeType: 'image/png', buffer: Buffer.alloc(10) },
    { name: 'valid.png', mimeType: 'image/png', buffer: await readFile(image) },
  ])
  await expect(page.getByLabel('Show in public gallery')).toHaveCount(1)
  await page.getByLabel('Show in public gallery').check()
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.getByText('Skipped non-media files')).toBeVisible()
  await expect(page.locator('.queue')).not.toContainText('skip.txt')
  await expect(page.locator('.queue')).toContainText('Please choose a valid media file.')
  await expect(page.getByRole('article')).toContainText('valid.png')
  await page.getByLabel('Language').selectOption('zh')
  await expect(page.locator('.queue')).toContainText('请选择有效的媒体文件')
  await page.getByRole('button', { name: '清空' }).click()
  await page.reload()
  await expect(page.getByRole('article')).toHaveCount(1)
  await expect(page.locator('.queue')).toHaveCount(0)
})

test('paste, cancel, retry and duplicate upload keep distinct media', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  await page.evaluate(async () => {
    const png = await (await fetch('/icon-192.png')).blob()
    const data = new DataTransfer()
    data.items.add(new File([png], 'pasted.png', { type: png.type }))
    window.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data }))
  })
  await expect(page.getByText('Added 1 file from the clipboard')).toBeVisible()
  let unblock!: () => void
  const pause = new Promise<void>((resolve) => {
    unblock = resolve
  })
  await page.route(
    '**/api/upload',
    async (route) => {
      await pause
      await route.abort()
    },
    { times: 1 },
  )
  const started = page.waitForRequest('**/api/upload')
  await page.getByLabel('Show in public gallery').check()
  await page.getByRole('button', { name: 'Start upload' }).click()
  await started
  await page.getByLabel('Cancel upload').click()
  unblock()
  await expect(page.locator('.queue')).toContainText('Cancelled')
  await page.getByLabel('Retry').click()
  await expect(page.getByRole('article')).toContainText('pasted.png')
  await page.locator('input[type=file]').setInputFiles(image)
  await page.getByLabel('Show in public gallery').check()
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.getByText('Uploaded icon-192.png')).toBeVisible()
  await expect(page.getByRole('article')).toHaveCount(2)
  await expect(page.getByRole('article').filter({ hasText: 'pasted.png' })).toHaveCount(1)
  await expect(page.getByRole('article').filter({ hasText: 'icon-192.png' })).toHaveCount(1)
  await page.reload()
  await expect(page.getByRole('article')).toHaveCount(2)
})

test('switching views during upload preserves the batch and respects the current gallery filter', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  const { promise, resolve } = Promise.withResolvers<void>()
  await page.route('**/api/upload', async (route) => {
    await promise
    await route.continue()
  })
  await page.locator('input[type=file]').setInputFiles(image)
  await page.getByRole('switch').check()
  const started = page.waitForRequest('**/api/upload')
  await page.getByText('Start upload').click()
  await started
  await page.getByRole('navigation').getByText('Public gallery').click()
  await page.getByLabel('Search by file or tag').fill('other')
  await expect(page.getByText('No matching media')).toBeVisible()
  const filtered = page.waitForResponse((response) => new URL(response.url()).searchParams.get('q') === 'other')
  resolve()
  const response = await filtered
  expect(response.ok()).toBeTruthy()
  expect((await response.json()).items).toEqual([])
  await expect(page.getByText('No matching media')).toBeVisible()
  await expect(page.getByRole('article')).toHaveCount(0)
  await page.getByLabel('Search by file or tag').clear()
  await expect(page.getByRole('article')).toContainText('icon-192.png')
  await page.getByRole('navigation').getByText('My uploads').click()
  await expect(page.getByRole('article')).toContainText('icon-192.png')
  await page.goBack()
  await page.goBack()
  await expect(page.locator('.queue-row').getByRole('link')).toHaveAttribute('href', /^\/i\//)
})
