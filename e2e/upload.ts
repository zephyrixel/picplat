import type { APIRequestContext, Page } from '@playwright/test'
import { readFile } from 'node:fs/promises'
import type { MediaItem, UploadReceipt } from '../web/src/types'
import { expect, image } from './fixtures'

export async function uploadImage(page: Page): Promise<MediaItem> {
  await page.locator('input[type=file]').setInputFiles(image)
  await page.getByLabel('Show in public gallery').check()
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const response = await uploaded
  expect(response.status()).toBe(200)
  const { media, management_token }: UploadReceipt = await response.json()
  expect(media.display_name).toBe('icon-192.png')
  expect(media.visibility).toBe('public')
  expect(management_token).toBeTruthy()
  await expect(page.getByRole('article')).toContainText(media.display_name)
  return media
}

export async function postImage(
  request: APIRequestContext,
  name: string,
  fields: Record<string, string> = {},
  path = image,
): Promise<UploadReceipt> {
  const response = await request.post('/api/upload', {
    multipart: { file: { name, mimeType: 'image/png', buffer: await readFile(path) }, ...fields },
  })
  expect(response.status()).toBe(200)
  expect(response.headers()['cache-control']).toBe('private, no-store')
  return response.json()
}

export async function storedReceipt(page: Page, id: string) {
  return page.evaluate(
    (key) =>
      new Promise<UploadReceipt | undefined>((resolve, reject) => {
        const open = indexedDB.open('picplat-upload-queue')
        open.onerror = () => reject(open.error)
        open.onsuccess = () => {
          const db = open.result
          const request = db.transaction('receipts', 'readonly').objectStore('receipts').get(key)
          request.onerror = () => reject(request.error)
          request.onsuccess = () => resolve(request.result)
          db.close()
        }
      }),
    id,
  )
}

export const navigate = (page: Page, name: string) =>
  page.getByRole('navigation').getByRole('link', { name, exact: true }).click()

export async function exportBackup(page: Page, name = 'Export backup') {
  const downloading = page.waitForEvent('download')
  await page.getByRole('button', { name }).click()
  const file = await downloading
  expect(file.suggestedFilename()).toMatch(/^picplat-.*\.json$/)
  return JSON.parse(await readFile(await file.path(), 'utf8'))
}

export async function importBackup(page: Page, data: unknown) {
  await page.locator('input[type=file][accept*=json]').setInputFiles({
    name: 'backup.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(data)),
  })
}

export async function expectNoAccountOrDeleteActions(page: Page) {
  const forbidden = /delete|sign in|log ?in|sign up|account|删除|登录|注册|账号|帐号/i
  for (const role of ['button', 'link', 'menuitem'] as const) {
    await expect(page.getByRole(role, { name: forbidden })).toHaveCount(0)
  }
}
