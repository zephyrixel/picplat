import { readFile } from 'node:fs/promises'
import { bucket, expect, image, test } from './fixtures'
import { uploadImage } from './upload'

test('albums, tags, folder, filtering and metadata removal preserve the original', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByText('Your gallery is empty')).toBeVisible()
  const item = await uploadImage(page)
  await page.getByRole('button', { name: 'Manage albums and tags' }).click()
  await page.getByLabel('New album name').fill('Travel')
  await page.getByRole('button', { name: 'Create album' }).click()
  await expect(page.getByLabel('Delete album Travel')).toBeVisible()
  await page.getByLabel('New tag name').fill('Coast')
  await page.getByRole('button', { name: 'Create tag' }).click()
  await expect(page.getByLabel('Delete tag Coast')).toBeVisible()
  await page.getByRole('checkbox', { name: 'Select ' + item.key }).check()
  await page.getByLabel('Move to album').selectOption({ label: 'Travel' })
  await page.getByLabel('Change folder').check()
  await page.getByLabel('Folder path').fill('Trips/July')
  await page.getByLabel('Change tags').check()
  await page.getByLabel('Comma-separated tags').fill('Coast, Summer')
  await page.getByRole('button', { name: 'Apply changes' }).click()
  const card = page.getByRole('article')
  await expect(card).toContainText('#Summer')
  await page.reload()
  await page.getByLabel('Filter by album').selectOption({ label: 'Travel (1)' })
  await page.getByLabel('Filter by tag').selectOption('Coast')
  await page.getByLabel('Filter by folder').selectOption('Trips/July')
  await expect(card).toContainText('Travel')
  const search = page.getByRole('textbox', { name: 'Search by file, tag or album' })
  await search.fill('Mountains')
  await expect(page.getByText('No matching images')).toBeVisible()
  await search.fill('Summer')
  await expect(card).toContainText('Trips/July')
  await search.clear()
  await page.getByRole('button', { name: 'Manage albums and tags' }).click()
  await page.getByLabel('Delete album Travel').click()
  await expect(page.getByLabel('Filter by album')).toHaveValue('')
  await page.getByLabel('Delete tag Coast').click()
  await expect(page.getByLabel('Filter by tag')).toHaveValue('')
  await page.reload()
  await expect(card).toContainText('#Summer')
  await expect(card).not.toContainText('#Coast')
  await expect(card).not.toContainText('Travel')
  await expect(card.getByRole('img')).toHaveAttribute('alt', item.key)
})

test('virtual gallery loads the next cursor and searches beyond the first page', async ({ page, site }) => {
  const body = await readFile(image)
  await site.s3!.putObjects(
    bucket,
    Array.from({ length: 45 }, (_, index) => ({
      key: `gallery/pic${index}.png`,
      body,
      contentType: 'image/png',
    })),
  )
  // Keep the cursor boundary outside the initial virtualizer overscan, even before images decode.
  await page.setViewportSize({ width: 800, height: 650 })
  const next = page.waitForResponse((response) => new URL(response.url()).searchParams.has('cursor'))
  await page.goto('/')
  await expect(page.getByText('40 images')).toBeVisible()
  await page.locator('.gallery-viewport').hover()
  await page.mouse.wheel(0, 6000)
  const response = await next
  expect(response.status()).toBe(200)
  expect((await response.json()).items).toHaveLength(5)
  await expect(page.getByText('45 images')).toBeVisible()
  await page.getByLabel('Sort').selectOption('oldest')
  await page.getByLabel('Search by file, tag or album').fill('pic22')
  await expect(page.getByRole('article')).toHaveCount(1)
  await expect(page.getByRole('article')).toContainText('pic22.png')
})

test('reconnect refreshes the gallery and keeps local files queued until requested', async ({
  page,
  context,
  site,
}) => {
  await page.goto('/')
  await expect(page.getByText('Your gallery is empty')).toBeVisible()
  await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true)
  await context.setOffline(true)
  await expect(page.getByRole('status')).toContainText('You’re offline')
  await page.locator('input[type=file]').setInputFiles(image)
  await site.s3!.putObjects(bucket, [
    { key: 'remote.png', body: await readFile('web/public/icon-512.png'), contentType: 'image/png' },
  ])
  await context.setOffline(false)
  await expect(page.getByRole('article')).toContainText('remote.png')
  await expect(page.getByRole('button', { name: 'Remove', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Start upload' }).click()
  await expect(page.getByRole('article')).toHaveCount(2)
})
