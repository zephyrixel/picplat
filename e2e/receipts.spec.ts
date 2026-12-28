import { readFile } from 'node:fs/promises'
import { DatabaseSync } from 'node:sqlite'
import type { UploadReceipt } from '../web/src/types'
import { expect, image, test } from './fixtures'
import { expectNoAccountOrDeleteActions, navigate, postImage, storedReceipt, uploadImage } from './upload'

test('batch settings, five clipboard formats and an unlisted next batch', async ({ page, site, request }) => {
  await page.goto('/')
  await expect(page.getByRole('switch')).not.toBeChecked()
  await page.getByRole('switch').check()
  await page.getByLabel('Tags', { exact: true }).fill('  sea, sun，sea  ,日落 ')
  const buffer = await readFile(image)
  await page.locator('input[type=file]').setInputFiles(
    ['one.png', 'two.png'].map((name) => ({
      name,
      mimeType: 'image/png',
      buffer,
    })),
  )
  await expect(page.locator('.queue')).toContainText('apply to all 2 queued files')
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.getByRole('article')).toHaveCount(2)
  const results = (await (await request.get('/api/media')).json()).items
  expect(results).toHaveLength(2)
  expect(new Set(results.map((item: { id: string }) => item.id)).size).toBe(2)
  for (const media of results) {
    expect(media.tags).toEqual(['sea', 'sun', '日落'])
    const row = page.locator('.queue-row').filter({ hasText: media.display_name })
    const link = site.origin + media.url
    await expect(row.getByRole('link')).toHaveText(link)
    await row.getByRole('button', { name: 'More copy formats' }).click()
    for (const [name, text] of [
      ['Direct link', link],
      ['Markdown', `![${media.display_name}](${link})`],
      ['HTML', `<img src="${link}" alt="${media.display_name}" />`],
      ['BBCode', `[img]${link}[/img]`],
      ['WebP variant', site.origin + media.variant_url],
    ]) {
      await row.getByRole('button', { name, exact: true }).click()
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(text)
    }
  }
  await page.locator('input[type=file]').setInputFiles(image)
  await expect(page.getByRole('switch')).not.toBeChecked()
  await expect(page.getByLabel('Tags', { exact: true })).toHaveValue('')
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const receipt: UploadReceipt = await (await uploaded).json()
  expect(receipt.media).toMatchObject({ visibility: 'unlisted', tags: [] })
  await expect(page.locator('.queue-row').getByRole('link')).toHaveCount(3)
  await expect(page.getByRole('article')).toHaveCount(2)
  await expectNoAccountOrDeleteActions(page)
  await page.getByRole('button', { name: 'Clear queue' }).click()
  await navigate(page, 'My uploads')
  await expect(page.getByRole('article')).toHaveCount(3)
  expect(await storedReceipt(page, receipt.media.id)).toEqual(receipt)
})

test('local token edits persist, control the public view and keep the original link', async ({ page, request }) => {
  await page.goto('/')
  await page.locator('input[type=file]').setInputFiles(image)
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const receipt: UploadReceipt = await (await uploaded).json()
  const path = '/api/media/' + receipt.media.id
  await expect(page.locator('.queue-row').getByRole('link')).toBeVisible()
  await navigate(page, 'My uploads')
  const local = page.getByRole('article')
  await expect(local).toHaveCount(1)
  await expect(page.locator('body')).not.toContainText(receipt.management_token)
  await local.getByRole('button', { name: 'Edit details' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('switch')).not.toBeChecked()
  await dialog.getByRole('switch').check()
  await dialog.getByLabel('Display name').fill('new 景色.png')
  await dialog.getByLabel('Tags').fill('wind, green')
  const changed = page.waitForResponse((r) => r.url().endsWith(path) && r.request().method() === 'PATCH')
  await dialog.getByText('Save changes').click()
  const response = await changed
  expect(response.status()).toBe(200)
  expect(response.request().headers()['x-management-token']).toBe(receipt.management_token)
  expect(response.request().postDataJSON()).toEqual({
    display_name: 'new 景色.png',
    tags: ['wind', 'green'],
    visibility: 'public',
  })
  await expect(dialog).toHaveCount(0)
  expect(await storedReceipt(page, receipt.media.id)).toEqual({ ...receipt, media: await response.json() })
  await page.reload()
  await expect(local).toContainText('new 景色.png')
  await expect(local).toContainText('Public')
  await expect(local).toContainText('#green')
  await postImage(request, 'another.png', { visibility: 'public', tags: 'greenery' })
  await navigate(page, 'Public gallery')
  const cards = page.getByRole('article')
  await expect(cards).toHaveCount(2)
  const exact = page.waitForResponse((r) => new URL(r.url()).searchParams.get('tag') === 'green')
  await page.getByRole('button', { name: '#green', exact: true }).click()
  expect((await exact).status()).toBe(200)
  await expect(cards).toHaveCount(1)
  await expect(cards).toContainText('new 景色.png')
  await expect(cards).not.toContainText(receipt.media.id)
  await page.getByRole('button', { name: 'Clear tag filter green' }).click()
  await expect(cards).toHaveCount(2)
  await navigate(page, 'My uploads')
  await local.getByText('Edit details').click()
  await dialog.getByRole('switch').uncheck()
  await dialog.getByLabel('Tags').clear()
  await dialog.getByText('Save changes').click()
  await expect(local).toContainText('Unlisted')
  await expect(local).not.toContainText('#green')
  await navigate(page, 'Public gallery')
  await expect(cards).toHaveCount(1)
  await expect(cards).toContainText('another.png')
  expect((await request.get(receipt.media.url)).status()).toBe(200)
  expect(await (await request.get(path)).json()).toMatchObject({
    visibility: 'unlisted',
    tags: [],
    display_name: 'new 景色.png',
  })
})

test('my uploads can permanently delete a server file with its management token', async ({ page, request }) => {
  await page.goto('/')
  const media = await uploadImage(page)
  expect((await storedReceipt(page, media.id))?.management_token).toBeTruthy()
  await navigate(page, 'My uploads')
  const card = page.getByRole('article')
  await card.getByText('Delete from server').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('permanently deletes the server file and cannot be undone')
  await expect(dialog).toContainText('CDN caches may remain until purge or expiry')
  await dialog.getByText('Cancel').click()
  await expect(card).toHaveCount(1)
  const deleted = page.waitForResponse(
    (response) => response.url().endsWith('/api/media/' + media.id) && response.request().method() === 'DELETE',
  )
  await card.getByText('Delete from server').click()
  await page.getByRole('dialog').getByText('Delete permanently').click()
  expect((await deleted).status()).toBe(204)
  await expect(card).toHaveCount(0)
  expect(await storedReceipt(page, media.id)).toBeUndefined()
  expect((await request.get('/api/media/' + media.id)).status()).toBe(404)
  expect((await request.get(media.url)).status()).toBe(404)
  expect((await request.get(media.variant_url!)).status()).toBe(404)
})

test('report from the public preview requires a reason and confirmation, without affecting the image', async ({
  page,
  request,
  site,
}) => {
  const { media } = await postImage(request, 'sea.png', { visibility: 'public' })
  await page.goto('/#gallery')
  const card = page.getByRole('article')
  await expect(card).toContainText(media.display_name)
  await expectNoAccountOrDeleteActions(page)
  await card.getByRole('img').click()
  const dialog = page.getByRole('dialog')
  await expectNoAccountOrDeleteActions(page)
  await dialog.getByText('Report media').click()
  await expect(dialog.getByText('Confirm report')).toBeDisabled()
  await dialog.getByLabel('Reason for reporting').fill('test')
  await dialog.getByText('Cancel').click()
  const db = new DatabaseSync(site.catalog, { readOnly: true })
  try {
    const reports = db.prepare('SELECT media_id, reason FROM reports')
    expect(reports.all()).toEqual([])
    await dialog.getByText('Report media').click()
    await dialog.getByLabel('Reason for reporting').fill('  Inappropriate content  ')
    const reported = page.waitForResponse('**/api/media/*/report')
    await dialog.getByText('Confirm report').click()
    const response = await reported
    expect(response.status()).toBe(201)
    expect(response.request().method()).toBe('POST')
    expect(response.request().headers()).not.toHaveProperty('x-management-token')
    await expect(page.getByText('Report submitted.', { exact: false })).toBeVisible()
    expect(reports.all()).toEqual([{ media_id: media.id, reason: 'Inappropriate content' }])
    await expect(dialog).toHaveCount(0)
    await expect(card).toContainText(media.display_name)
  } finally {
    db.close()
  }
})

test('mobile Chinese controls, keyboard editing and local removal confirmation', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/')
  await page.getByLabel('Language').selectOption('zh')
  await expect(page.getByText('不公开 ≠ 私有', { exact: false })).toBeInViewport({ ratio: 1 })
  await expect(page.getByText('请备份管理令牌', { exact: false })).toBeInViewport({ ratio: 1 })
  await page.locator('input[type=file]').setInputFiles(image)
  await page.getByText('开始上传').click()
  await expect(page.locator('.queue-row').getByRole('link')).toBeVisible()
  await navigate(page, '我的上传')
  const entry = page.getByRole('article')
  await expect(entry).toContainText('不公开')
  await entry.getByText('编辑信息').press('Enter')
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByLabel('显示名称')).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(dialog.getByRole('switch')).toBeFocused()
  await page.keyboard.press('Space')
  await page.keyboard.press('Tab')
  await expect(dialog.getByLabel('标签')).toBeFocused()
  await dialog.getByLabel('标签').fill('春日，风光')
  await page.keyboard.press('Enter')
  await expect(dialog).toHaveCount(0)
  await expect(entry).toContainText('#春日')
  await expect(entry).toContainText('#风光')
  await entry.getByLabel('更多复制格式').press('Enter')
  await entry.getByText('Markdown').click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toContain('![icon-192.png](')
  await entry.getByText('移除本地记录').press('Enter')
  await expect(dialog).toContainText('直链和公开状态不变')
  await expect(dialog.getByText('取消')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(entry).toHaveCount(1)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  await navigate(page, '公共图库')
  await expect(entry).toContainText('icon-192.png')
  await expect(entry).toContainText('#春日')
  await entry.getByRole('img').click()
  await expect(dialog.getByText('举报媒体')).toBeVisible()
  await expectNoAccountOrDeleteActions(page)
})
