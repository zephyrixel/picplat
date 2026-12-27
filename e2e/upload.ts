import type { Page } from '@playwright/test'
import type { ImageItem } from '../web/src/types'
import { expect, image } from './fixtures'

export async function uploadImage(page: Page): Promise<ImageItem> {
  await page.locator('input[type=file]').setInputFiles(image)
  const uploaded = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  const response = await uploaded
  expect(response.status()).toBe(200)
  const item: ImageItem = await response.json()
  await expect(page.getByRole('article')).toContainText('icon-192.png')
  return item
}
