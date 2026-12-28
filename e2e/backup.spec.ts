import { expect, test } from './fixtures'
import {
  expectNoAccountOrDeleteActions,
  exportBackup,
  importBackup,
  navigate,
  postImage,
  storedReceipt,
  uploadImage,
} from './upload'

test('JSON backup is isolated per browser, validated, merged and usable after local removal', async ({
  page,
  browser,
  site,
  request,
}) => {
  await page.goto('/')
  const media = await uploadImage(page)
  const receipt = (await storedReceipt(page, media.id))!
  await navigate(page, 'My uploads')
  const exported = await exportBackup(page)
  expect(exported).toEqual({ version: 1, origin: site.origin, receipts: [receipt] })
  const deletions: string[] = []
  page.on('request', (r) => {
    if (r.method() === 'DELETE') deletions.push(r.url())
  })
  const card = page.getByRole('article')
  await card.getByText('Remove local record').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('The file on the server cannot be deleted')
  await expectNoAccountOrDeleteActions(page)
  await dialog.getByText('Cancel').click()
  await expect(card).toHaveCount(1)
  await card.getByText('Remove local record').click()
  await dialog.getByText('Remove local record only').click()
  await expect(card).toHaveCount(0)
  await page.reload()
  await expect(page.getByText('No uploads saved here yet')).toBeVisible()
  expect(await storedReceipt(page, media.id)).toBeUndefined()
  expect(deletions).toEqual([])
  expect((await request.get(media.url)).status()).toBe(200)
  expect((await (await request.get('/api/media')).json()).items[0].id).toBe(media.id)
  await importBackup(page, { ...exported, receipts: [receipt, { ...receipt, management_token: 'broken' }] })
  await expect(page.getByText('Import failed.', { exact: false })).toBeVisible()
  expect(await storedReceipt(page, media.id)).toBeUndefined()
  await importBackup(page, { ...exported, receipts: [receipt, receipt] })
  await expect(page.getByText('Restored 1.', { exact: false })).toBeVisible()
  await expect(card).toHaveCount(1)
  await importBackup(page, { ...exported, receipts: [{ ...receipt, media: { ...media, display_name: 'stale.png' } }] })
  await expect(page.getByText('Restored 0.', { exact: false })).toBeVisible()
  await expect(card).toContainText(media.display_name)
  expect(await storedReceipt(page, media.id)).toEqual(receipt)

  const fresh = await browser.newPage({ locale: 'en-US' })
  try {
    await fresh.goto(site.origin + '/#uploads')
    await expect(fresh.getByText('No uploads saved here yet')).toBeVisible()
    await importBackup(fresh, exported)
    const entry = fresh.getByRole('article')
    await expect(entry).toHaveCount(1)
    await fresh.reload()
    await entry.getByText('Edit details').click()
    await fresh.getByRole('switch').uncheck()
    await fresh.getByText('Save changes').click()
    await expect(entry).toContainText('Unlisted')
    expect((await (await request.get('/api/media')).json()).items).toEqual([])
    expect((await request.get(media.url)).status()).toBe(200)
    await card.getByLabel('Refresh details and links').click()
    await expect(card).toContainText('Unlisted')
  } finally {
    await fresh.close()
  }
})

test('wrong site, invalid links and bad metadata fail before any records are written', async ({
  page,
  request,
  site,
}) => {
  const receipt = await postImage(request, 'original.png')
  const data = { version: 1, origin: site.origin, receipts: [receipt] }
  await page.goto('/#uploads')
  await expect(page.getByText('No uploads saved here yet')).toBeVisible()
  for (const invalid of [
    { ...data, origin: 'https://example.org' },
    { ...data, version: 2 },
    ...[
      { url: 'javascript:void(0)' },
      { tags: [1] },
      { display_name: '' },
      { visibility: 'private' },
      { kind: 'audio' },
      { duration: -1 },
      { content_type: 'image/unknown' },
      { expires_at: 1e15 },
      { id: '../other' },
      { created_at: 'invalid' },
    ].map((fields) => ({ ...data, receipts: [receipt, { ...receipt, media: { ...receipt.media, ...fields } }] })),
  ]) {
    await importBackup(page, invalid)
    const failure = page.getByText('Import failed.', { exact: false })
    await expect(failure).toBeVisible()
    expect(await storedReceipt(page, receipt.media.id)).toBeUndefined()
    await page.reload()
    await expect(page.getByText('No uploads saved here yet')).toBeVisible()
  }
})

test('a denied edit never overwrites the local receipt or exposes the management token', async ({
  page,
  site,
  request,
}) => {
  const original = await postImage(request, 'original.png')
  const receipt = { ...original, management_token: 'a'.repeat(43) }
  await page.goto('/#uploads')
  await expect(page.getByText('No uploads saved here yet')).toBeVisible()
  await importBackup(page, { version: 1, origin: site.origin, receipts: [receipt] })
  await page.getByText('Edit details').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Display name').fill('bad/name')
  await expect(dialog.getByText('Save changes')).toBeDisabled()
  await dialog.getByLabel('Display name').fill('name.png')
  await dialog.getByLabel('Tags').fill('x'.repeat(81))
  await expect(dialog.getByText('Save changes')).toBeDisabled()
  await dialog.getByLabel('Tags').fill('山, 海')
  await dialog.getByRole('switch').check()
  const denied = page.waitForResponse('**/api/media/*')
  await dialog.getByText('Save changes').click()
  expect((await denied).status()).toBe(403)
  await expect(dialog.getByRole('alert')).toContainText('Access denied')
  await expect(page.locator('body')).not.toContainText(receipt.management_token)
  expect(await storedReceipt(page, receipt.media.id)).toEqual(receipt)
  expect((await (await request.get('/api/media')).json()).items).toEqual([])
})

test.describe('signed receipt backups', () => {
  test.use({ mode: 'signed' })

  test('restore keeps signatures, expired links can be refreshed without losing the management token', async ({
    page,
    request,
    site,
  }) => {
    const receipt = await postImage(request, 'signed.png')
    const { media } = receipt
    await page.goto('/#uploads')
    await expect(page.getByText('No uploads saved here yet')).toBeVisible()
    await importBackup(page, { version: 1, origin: site.origin, receipts: [receipt] })
    const card = page.getByRole('article')
    await expect(card.getByRole('link')).toHaveAttribute('href', media.url)
    expect(await storedReceipt(page, media.id)).toEqual(receipt)
    await card.getByLabel('More copy formats').click()
    await card.getByText('WebP variant').click()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(site.origin + media.variant_url)
    await page.clock.setFixedTime(new Date((media.expires_at! + 1) * 1000))
    await page.reload()
    await expect(card).toContainText('Link expired')
    await expect(card.getByRole('link')).toHaveCount(0)
    await page.clock.setFixedTime(new Date((media.expires_at! - 60) * 1000))
    const refreshed = page.waitForResponse('**/api/media/' + media.id)
    await card.getByLabel('Refresh details and links').click()
    const response = await refreshed
    const latest = await response.json()
    await expect(card.getByRole('link')).toHaveAttribute('href', latest.url)
    expect(await storedReceipt(page, media.id)).toEqual({ ...receipt, media: latest })
    expect((await request.get(latest.url)).status()).toBe(200)
  })
})
