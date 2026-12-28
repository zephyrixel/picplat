import type { Page } from '@playwright/test'
import type { UploadReceipt } from '../web/src/types'
import { expect, image, test, waitForAppShell } from './fixtures'
import { exportBackup, postImage, storedReceipt } from './upload'

async function legacyDatabase(page: Page, receipt?: UploadReceipt) {
  // Seed a real v1 database before the app shell gets a chance to open it.
  await page.goto('/api/health')
  await page.evaluate(
    (entry) =>
      new Promise<void>((resolve, reject) => {
        const open = indexedDB.open('picplat-upload-queue', 1)
        open.onupgradeneeded = () => open.result.createObjectStore('failed', { keyPath: 'id' })
        open.onerror = () => reject(open.error)
        open.onsuccess = () => {
          const db = open.result
          if (!entry) {
            db.onversionchange = () => {} // Old pages do not cooperate with an upgrade.
            resolve()
            return
          }
          const { kind, duration, ...media } = entry.media
          localStorage.setItem('picplat-media:' + media.id, JSON.stringify({ ...entry, media }))
          localStorage.setItem('picplat-media:damaged', 'unreadable')
          const tx = db.transaction('failed', 'readwrite')
          tx.objectStore('failed').put({
            id: 'previous',
            name: 'retry.png',
            file: new Blob(['bad']),
            type: 'image/png',
            lastModified: 10,
            errorCode: 'unsupported',
            visibility: 'public',
          })
          tx.oncomplete = () => {
            db.close()
            resolve()
          }
          tx.onerror = () => reject(tx.error)
        }
      }),
    receipt,
  )
}

test('v1 queue and old localStorage receipts survive upgrade and remain separate offline', async ({
  page,
  request,
  context,
}) => {
  const receipt = await postImage(request, '之前的图片.jpg', { tags: '山,水' })
  await legacyDatabase(page, receipt)
  await page.goto('/#uploads')
  const entry = page.getByRole('article')
  await expect(entry).toContainText('之前的图片.jpg')
  await expect(entry).toContainText('Unlisted')
  await expect(entry).toContainText('#山')
  expect(await storedReceipt(page, receipt.media.id)).toEqual(receipt)
  expect(
    await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('picplat-media:'))),
  ).toEqual(['picplat-media:damaged'])
  await page.getByRole('navigation').getByText('Upload', { exact: true }).click()
  const retry = page.locator('.queue-row')
  await expect(retry).toContainText('retry.png')
  await expect(retry).toContainText('Public')
  await expect(retry).toContainText('Please choose a valid media file.')
  await page.getByText('Clear queue').click()
  await waitForAppShell(page)
  await context.setOffline(true)
  await page.goto('/#uploads')
  await page.reload()
  await expect(entry).toContainText('之前的图片.jpg')
  await expect(entry.getByText('Edit details')).toBeDisabled()
  await expect(page.getByText('Export backup')).toBeEnabled()
  await expect(entry.getByRole('link')).toHaveAttribute('href', receipt.media.url)
  await context.setOffline(false)
  await expect(entry.getByText('Edit details')).toBeEnabled()
  await page.getByRole('navigation').getByText('Upload', { exact: true }).click()
  await expect(retry).toHaveCount(0)
})

test('a blocked database upgrade leaves the one-time token available for emergency export', async ({
  page,
  context,
  site,
}) => {
  const oldTab = await context.newPage()
  await legacyDatabase(oldTab)
  try {
    await page.goto('/')
    await expect(page.getByRole('alert')).toContainText('Export a backup')
    await page.locator('input[type=file]').setInputFiles(image)
    const uploaded = page.waitForResponse('**/api/upload')
    await page.getByText('Start upload').click()
    const receipt = await (await uploaded).json()
    await expect(page.locator('.queue-row').getByRole('link')).toHaveAttribute('href', receipt.media.url)
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0)
    await page.getByRole('navigation').getByText('My uploads').click()
    expect(await exportBackup(page)).toEqual({
      version: 1,
      origin: site.origin,
      receipts: [receipt],
    })
  } finally {
    await oldTab.close()
  }
})

test('a second tab sees uploads and removals, even when a thumbnail is still missing', async ({
  page,
  context,
  site,
}) => {
  await page.goto('/')
  const tab = await context.newPage()
  await tab.route('**/i/*?thumbnail=1', (route) => route.fulfill({ status: 404 }))
  await tab.goto(site.origin + '/#uploads')
  await expect(tab.getByText('No uploads saved here yet')).toBeVisible()
  await page.locator('input[type=file]').setInputFiles(image)
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByText('Start upload').click()
  const { media } = await (await uploaded).json()
  await expect(page.locator('.queue-row').getByRole('link')).toHaveAttribute('href', media.url)
  const entry = tab.getByRole('article')
  await expect(entry).toContainText(media.display_name)
  await expect(entry.getByRole('img')).toHaveAttribute('src', media.url)
  await expect(entry.getByRole('img')).toHaveJSProperty('naturalWidth', 192)
  await entry.getByText('Remove local record').click()
  await tab.getByText('Remove local record only').click()
  await expect(tab.getByText('No uploads saved here yet')).toBeVisible()
  await expect(page.locator('.queue-row')).toHaveCount(0)
  await page.getByRole('navigation').getByText('My uploads').click()
  await expect(page.getByText('No uploads saved here yet')).toBeVisible()
  expect(await storedReceipt(page, media.id)).toBeUndefined()
})

test('browsing without site storage still supports a direct link and export', async ({ page }) => {
  await page.addInitScript(() => {
    const denied = () => {
      throw new DOMException('Storage disabled', 'SecurityError')
    }
    Object.defineProperty(window, 'localStorage', { get: denied })
    Object.defineProperty(window, 'indexedDB', { get: denied })
  })
  await page.goto('/')
  await expect(page.getByRole('alert')).toContainText('Export a backup')
  await page.locator('input[type=file]').setInputFiles(image)
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByText('Start upload').click()
  const receipt = await (await uploaded).json()
  await expect(page.locator('.queue-row').getByRole('link')).toHaveAttribute('href', receipt.media.url)
  await page.getByLabel('Language').selectOption('zh')
  await page.getByLabel('切换主题').click()
  await page.getByRole('navigation').getByText('我的上传').click()
  await expect(page.getByRole('article')).toContainText(receipt.media.display_name)
  expect((await exportBackup(page, '导出备份')).receipts).toEqual([receipt])
})
