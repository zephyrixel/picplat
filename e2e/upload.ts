import type { APIRequestContext, Page } from '@playwright/test'
import { readFile } from 'node:fs/promises'
import type { ImageItem, UploadReceipt } from '../web/src/types'
import { expect, image } from './fixtures'

export async function uploadImage(page: Page): Promise<ImageItem> {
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
