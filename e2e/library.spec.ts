import { createReadStream } from 'node:fs'
import { expect, image, test, waitForAppShell } from './fixtures'
import { postImage, storedReceipt, uploadImage } from './upload'

test('public search follows token-scoped changes to the name and tags', async ({ page, request }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  const item = await uploadImage(page)
  const receipt = (await storedReceipt(page, item.id))!
  expect(receipt.media).toEqual(item)
  const patch = (data: object) =>
    request.patch('/api/media/' + item.id, {
      headers: { 'x-management-token': receipt.management_token },
      data,
    })
  expect((await patch({ display_name: '夏日 🐟.png', tags: ['Coast', 'Summer'] })).status()).toBe(200)
  await page.reload()
  const card = page.getByRole('article')
  await expect(card).toContainText('#Summer')
  await expect(card).toContainText('#Coast')
  const search = page.getByRole('textbox', { name: 'Search by file or tag' })
  await search.fill('Mountains')
  await expect(page.getByText('No matching media')).toBeVisible()
  await search.fill('Summer')
  await expect(card).toContainText('夏日 🐟.png')
  await search.clear()
  expect((await patch({ tags: ['Summer'] })).status()).toBe(200)
  await page.reload()
  await expect(card).toContainText('#Summer')
  await expect(card).not.toContainText('#Coast')
  await expect(card.getByRole('img')).toHaveAttribute('alt', '夏日 🐟.png')
  expect((await request.get(item.url)).status()).toBe(200)
})

test.describe('pagination', () => {
  test.use({ settings: { RATE_LIMIT_UPLOAD_PER_MINUTE: '60' } })
  test('virtual gallery loads the next cursor and searches beyond the first page', async ({ page, request }) => {
    const audio = await request.post('/api/upload', {
      multipart: { file: createReadStream('e2e/fixtures/silence.mp3'), visibility: 'public' },
    })
    expect(audio.ok()).toBe(true)
    for (let index = 0; index < 44; index++) {
      await postImage(request, `pic${index}.png`, { visibility: 'public' })
    }
    // Keep the cursor boundary outside the initial virtualizer overscan, even before images decode.
    await page.setViewportSize({ width: 800, height: 650 })
    const next = page.waitForResponse((response) => new URL(response.url()).searchParams.has('cursor'))
    await page.goto('/')
    await expect(page.getByText('40 items')).toBeVisible()
    await page.locator('.gallery-viewport').hover()
    await page.mouse.wheel(0, 6000)
    const response = await next
    expect(response.status()).toBe(200)
    expect((await response.json()).items).toHaveLength(5)
    await expect(page.getByText('45 items')).toBeVisible()
    // A local type filter with zero hits on page one must still reach page two.
    await page.reload()
    await expect(page.getByText('40 items')).toBeVisible()
    await page.getByLabel('Media type').selectOption('audio')
    await expect(page.getByRole('article')).toContainText('silence.mp3')
    await page.getByLabel('Media type').selectOption('image')
    await expect(page.getByText('44 items')).toBeVisible()
    await page.getByLabel('Sort').selectOption('oldest')
    await page.getByLabel('Search by file or tag').fill('pic22')
    await expect(page.getByRole('article')).toHaveCount(1)
    await expect(page.getByRole('article')).toContainText('pic22.png')
  })
})

test('reconnect refreshes the gallery and keeps local files queued until requested', async ({
  page,
  context,
  request,
}) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  await waitForAppShell(page)
  await context.setOffline(true)
  await expect(page.getByRole('status')).toContainText('You’re offline')
  await page.locator('input[type=file]').setInputFiles(image)
  await postImage(request, 'remote.png', { visibility: 'public' }, 'web/public/icon-512.png')
  await context.setOffline(false)
  await expect(page.getByRole('article')).toContainText('remote.png')
  await expect(page.getByRole('button', { name: 'Remove from queue', exact: true })).toBeVisible()
  await page.getByLabel('Show in public gallery').check()
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.getByRole('article')).toHaveCount(2)
})
