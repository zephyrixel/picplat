import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import { exportBackup, importBackup, navigate, postImage } from './upload'

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const collectionName = (page: Page) => page.getByLabel('Collection title')
const description = (page: Page) => page.getByLabel('Description (optional')
const cards = (page: Page) => page.getByRole('article')
const publicCollections = (page: Page) => page.getByRole('region', { name: 'Public collections' })
const thread = (page: Page) => page.getByRole('region', { name: 'Discussion' })
const comments = (page: Page) => thread(page).getByRole('listitem')

async function post(page: Page, body: string, reply = false) {
  await thread(page).getByRole('textbox', { name: 'Comment', exact: true }).fill(body)
  await button(page, reply ? 'Post reply' : 'Post comment').click()
  await expect(comments(page).filter({ hasText: body }).first()).toBeVisible()
}

async function create(page: Page, title: string, publish = false) {
  await navigate(page, 'Collections')
  await button(page, 'New collection').click()
  await collectionName(page).fill(title)
  await description(page).fill('Early morning')
  await page.getByLabel('Tags', { exact: true }).fill('beach, 夏天')
  const toggle = page.getByRole('switch')
  await expect(toggle).not.toBeChecked()
  if (publish) await toggle.check()
  await button(page, 'Create collection').click()
  await expect(page).toHaveURL(/\/c\/[\da-f-]+$/)
  await expect(page.getByRole('heading', { name: title })).toBeVisible()
  await expect(page.getByText('This collection is empty')).toBeVisible()
}

test('curate other uploads and own unlisted media, confirm exposure, reorder, edit, search, restore and delete', async ({
  page,
  request,
  site,
  browser,
}) => {
  const other = await postImage(request, 'other.png', { visibility: 'public' })
  const own = await postImage(request, 'secret.png')
  await page.goto('/#uploads')
  await importBackup(page, { version: 1, origin: site.origin, receipts: [own] })
  await expect(cards(page)).toContainText('secret.png')
  await create(page, 'Postcards')
  const url = page.url()
  const id = url.split('/').pop()!
  const path = '/api/collections/' + id
  const read = async () => (await request.get(path)).json()
  await expect(page.getByText('Early morning')).toBeVisible()
  expect((await (await request.get('/api/collections')).json()).items).toEqual([])
  await button(page, 'Copy collection link').click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(url)

  await navigate(page, 'Public gallery')
  await button(page, 'other.png').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Choose a collection').selectOption(id)
  await dialog.getByText('Add to collection').click()
  await expect(page.getByText('Added to collection')).toBeVisible()
  await dialog.getByLabel('Close', { exact: true }).click()
  await page.goto(url)
  await expect(cards(page)).toContainText('other.png')
  await page.getByLabel('Choose from my uploads').selectOption(own.media.id)
  await button(page, 'Add to collection').click()
  await expect(cards(page)).toHaveCount(2)
  await button(page, 'Move up').last().click()
  await expect(cards(page).first()).toContainText('secret.png')
  await cards(page).last().getByText('Copy direct link').click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(site.origin + other.media.url)
  await page.reload()
  await expect(cards(page).first()).toContainText('secret.png')
  await button(page, 'Remove from collection').last().click()
  await expect(cards(page)).toHaveCount(1)
  await page.getByLabel('Media link or ID').fill(site.origin + other.media.url)
  await button(page, 'Add to collection').click()
  await expect(cards(page)).toHaveCount(2)
  await button(page, 'Edit collection').click()
  await collectionName(page).fill('Summer postcards')
  await description(page).fill('Orange skies\n沿海日记')
  await page.getByRole('switch').check()
  const save = button(page, 'Save changes')
  page.once('dialog', async (d) => {
    expect(d.message()).toContain('reveal your unlisted media')
    await d.dismiss()
  })
  await save.click()
  expect((await read()).visibility).toBe('unlisted')
  page.once('dialog', (d) => d.accept())
  await save.click()
  await expect(page.getByRole('heading', { name: 'Summer postcards' })).toBeVisible()
  const data = await read()
  expect(data.visibility).toBe('public')
  expect(data.items.map((v: { id: string }) => v.id)).toEqual([own.media.id, other.media.id])
  expect(JSON.stringify(data)).not.toContain('management_token')
  expect((await (await request.get('/api/media')).json()).items).toHaveLength(1)
  await navigate(page, 'Collections')
  const search = page.getByLabel('Search titles')
  await search.fill('missing')
  await expect(page.getByText('No public collections found')).toBeVisible()
  await search.fill('沿海')
  const list = publicCollections(page)
  await expect(list.getByRole('article')).toContainText('Orange skies')
  await search.fill('BEACH')
  await expect(list.getByRole('link', { name: 'Summer postcards' })).toBeVisible()

  await navigate(page, 'My uploads')
  const backup = await exportBackup(page)
  expect(backup.collections).toEqual([{ id, title: 'Summer postcards', management_token: expect.any(String) }])
  const fresh = await browser.newPage({ locale: 'en-US' })
  try {
    await fresh.goto(url)
    await expect(cards(fresh)).toHaveCount(2)
    await expect(button(fresh, 'Edit collection')).toHaveCount(0)
    await navigate(fresh, 'My uploads')
    await importBackup(fresh, { ...backup, collections: [{ ...backup.collections[0], management_token: 'invalid' }] })
    await expect(fresh.getByText('Import failed.', { exact: false })).toBeVisible()
    await expect(cards(fresh)).toHaveCount(0)
    await importBackup(fresh, backup)
    await fresh.getByRole('link', { name: 'Summer postcards' }).click()
    await expect(button(fresh, 'Edit collection')).toBeVisible()
    expect(
      (
        await request.patch('/api/media/' + other.media.id, {
          headers: { 'x-management-token': other.management_token },
          data: { visibility: 'unlisted' },
        })
      ).ok(),
    ).toBeTruthy()
    await fresh.reload()
    await expect(cards(fresh)).toHaveCount(1)
    expect(JSON.stringify(await read())).not.toContain(other.media.id)
    fresh.once('dialog', (d) => d.accept())
    await button(fresh, 'Delete collection').click()
    await expect(fresh).toHaveURL(site.origin + '/#collections')
    expect((await request.get(path)).status()).toBe(404)
    expect((await request.get(own.media.url)).status()).toBe(200)
    expect((await request.get(other.media.url)).status()).toBe(200)
  } finally {
    await fresh.close()
  }
})

test('public collection requires confirmation on each new unlisted addition, including direct API calls', async ({
  page,
  site,
  request,
}) => {
  const own = await postImage(request, 'local.png')
  await page.goto('/#uploads')
  await importBackup(page, { version: 1, origin: site.origin, receipts: [own] })
  await expect(cards(page)).toHaveCount(1)
  await create(page, 'Shared', true)
  await page.getByLabel('Choose from my uploads').selectOption(own.media.id)
  const add = button(page, 'Add to collection')
  await Promise.all([page.waitForEvent('dialog').then((d) => d.dismiss()), add.click()])
  await expect(add).toBeEnabled()
  await expect(cards(page)).toHaveCount(0)
  await Promise.all([page.waitForEvent('dialog').then((d) => d.accept()), add.click()])
  await expect(cards(page)).toHaveCount(1)
  const entry = { media_id: own.media.id, management_token: own.management_token }
  const make = (data: object) =>
    request.post('/api/collections', { data: { title: 'Public', visibility: 'public', ...data } })
  expect((await make({ items: [{ media_id: own.media.id }], confirm_unlisted: true })).status()).toBe(403)
  expect((await make({ items: [entry] })).status()).toBe(409)
  const path = '/api/collections/' + page.url().split('/').pop()
  expect((await request.patch(path, { data: { title: 'no' } })).status()).toBe(403)
  expect((await request.delete(path, { headers: { 'x-management-token': own.management_token } })).status()).toBe(403)
  expect((await (await request.get('/api/collections')).json()).items).toHaveLength(1)
})

test.describe('discussion and moderation', () => {
  test.use({ mode: 'admin' })
  test('unlisted media via a discussion link, per-browser likes, replies, reporting, owner and admin deletion', async ({
    page,
    browser,
    request,
    site,
  }) => {
    const { media } = await postImage(request, 'unlisted.png')
    const url = site.origin + '/#media/' + media.id
    await page.goto(url)
    await expect(page.getByRole('dialog')).toBeVisible()
    await button(page, 'Copy discussion link').click()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(url)
    await button(page, 'Like · 0').click()
    await expect(button(page, 'Unlike · 1')).toBeVisible()
    await page.reload()
    await button(page, 'Unlike · 1').click()
    await expect(button(page, 'Like · 0')).toBeVisible()
    await button(page, 'Like · 0').click()
    await thread(page).getByLabel('Nickname').fill('Mei')
    await post(page, 'The first comment')
    const visitor = await browser.newPage({ locale: 'en-US' })
    try {
      await visitor.goto(url)
      await button(visitor, 'Like · 1').click()
      await expect(button(visitor, 'Unlike · 2')).toBeVisible()
      await expect(button(visitor, 'Delete my comment')).toHaveCount(0)
      await button(visitor, 'Reply').click()
      await post(visitor, 'Second message', true)
      await expect(comments(visitor).first()).toContainText('Reply to Mei')
      await expect(button(visitor, 'Reply')).toHaveCount(1)
      await visitor.getByLabel('Comment order').selectOption('oldest')
      await expect(comments(visitor).first()).not.toContainText('Second message')
      await visitor.getByLabel('Comment order').selectOption('newest')
      await expect(comments(visitor).first()).toContainText('Second message')
      await page.reload()
      await expect(comments(page)).toHaveCount(2)
      page.once('dialog', (d) => d.accept())
      await button(page, 'Delete my comment').click()
      await expect(comments(page)).toHaveCount(1)
      await expect(comments(page)).not.toContainText('The first comment')
      await button(page, 'Report comment').click()
      await page.getByLabel('Reason for reporting').fill('spam')
      await button(page, 'Confirm report').click()
      await expect(page.getByText('Report submitted.', { exact: false })).toBeVisible()
      const headers = { 'x-admin-token': site.adminToken }
      const reports = async () => (await (await request.get('/api/admin/reports', { headers })).json()).items
      const [entry] = await reports()
      expect(entry).toMatchObject({ reason: 'spam', comment_body: 'Second message' })
      const path = '/api/admin/comments/' + entry.comment_id
      expect((await request.delete(path)).status()).toBe(403)
      expect((await request.delete(path, { headers })).status()).toBe(204)
      expect(await reports()).toEqual([])
      await page.reload()
      await expect(thread(page)).toContainText('Comments · 0')
      expect((await (await request.get('/api/media?sort=likes')).json()).items).toEqual([])
      expect(await (await request.get('/api/media/' + media.id)).json()).toMatchObject({
        like_count: 2,
        comment_count: 0,
      })
    } finally {
      await visitor.close()
    }
  })
})

test('gallery and collection rankings respond to likes and comments, unlisted sets stay out', async ({
  page,
  request,
}) => {
  const { media } = await postImage(request, 'older.png', { visibility: 'public' })
  await postImage(request, 'newest.png', { visibility: 'public' })
  await page.goto('/#gallery')
  await expect(cards(page).first()).toContainText('newest.png')
  await button(page, 'older.png').click()
  await button(page, 'Like · 0').click()
  await post(page, 'Beautiful')
  await page.getByRole('dialog').getByLabel('Close', { exact: true }).click()
  await expect(cards(page).last().getByLabel('Likes · 1')).toBeVisible()
  await expect(cards(page).last().getByLabel('Comments · 1')).toBeVisible()
  for (const sort of ['likes', 'comments']) {
    await page.getByLabel('Sort', { exact: true }).selectOption(sort)
    await expect(cards(page).first()).toContainText('older.png')
    expect((await (await request.get('/api/media?sort=' + sort)).json()).items[0].id).toBe(media.id)
  }
  await create(page, 'Private')
  await button(page, 'Like · 0').click()
  await post(page, 'Unlisted discussion')
  await create(page, 'Favorite', true)
  await button(page, 'Like · 0').click()
  await expect(button(page, 'Unlike · 1')).toBeVisible()
  await create(page, 'Active', true)
  await post(page, 'First')
  await post(page, 'Another')
  await create(page, 'New', true)
  await navigate(page, 'Collections')
  const list = publicCollections(page)
  const first = list.getByRole('article').first()
  await expect(list.getByRole('article')).toHaveCount(3)
  await expect(first.getByRole('heading')).toHaveText('New')
  await list.getByLabel('Sort').selectOption('likes')
  await expect(first.getByRole('heading')).toHaveText('Favorite')
  await list.getByLabel('Sort').selectOption('comments')
  await expect(first.getByRole('heading')).toHaveText('Active')
  await expect(first.getByLabel('Comments · 2')).toBeVisible()
  await first.getByRole('link').click()
  await expect(comments(page)).toHaveCount(2)
  await page.getByLabel('Comment order').selectOption('oldest')
  await expect(comments(page).first()).toContainText('First')
})

test.describe('signed collection delivery', () => {
  test.use({ mode: 'signed' })
  test('each signed link survives curation and copying on a narrow screen', async ({ page, request, site }) => {
    const { media } = await postImage(request, 'tide.png', { visibility: 'public' })
    await page.setViewportSize({ width: 360, height: 740 })
    await page.goto('/')
    await create(page, 'Tides', true)
    await page.getByLabel('Media link or ID').fill(site.origin + media.url)
    const edited = page.waitForResponse((response) => response.request().method() === 'PATCH')
    await button(page, 'Add to collection').click()
    const [nested] = (await (await edited).json()).items
    expect(nested.expires_at).toBeTruthy()
    expect(nested.url).toContain('/i/' + media.id + '?')
    await button(page, 'Copy direct link').click()
    const copied = await page.evaluate(() => navigator.clipboard.readText())
    expect(copied).toBe(site.origin + nested.url)
    expect((await request.get(copied)).status()).toBe(200)
    expect((await request.get('/i/' + media.id)).status()).toBe(403)
    await expect(page.getByRole('img', { name: 'tide.png' })).toBeVisible()
    await button(page, 'Edit collection').click()
    await collectionName(page).fill('山'.repeat(115))
    await description(page).fill('海'.repeat(300))
    await button(page, 'Save changes').click()
    await expect(page.getByRole('heading', { name: '山'.repeat(115) })).toBeVisible()
    const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)
    expect(await fits()).toBe(true)
    await button(page, 'tide.png').click()
    await expect(page.getByRole('dialog')).toBeVisible()
    expect(await page.getByRole('dialog').evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true)
    await page.keyboard.press('Escape')
    await navigate(page, 'Collections')
    await expect(cards(page)).toHaveCount(1)
    expect(await fits()).toBe(true)
  })
})

test.describe('moderated collections', () => {
  test.use({ mode: 'admin' })
  test('withdrawn and deleted items leave no cards, counts, links or writable discussion', async ({
    request,
    site,
  }) => {
    const media = (await postImage(request, 'hidden.jpg', { visibility: 'public' })).media
    const other = (await postImage(request, 'taken-down.jpg', { visibility: 'public' })).media
    const created = await request.post('/api/collections', {
      data: { title: 'Shared', visibility: 'public', items: [media, other].map(({ id }) => ({ media_id: id })) },
    })
    const { collection } = await created.json()
    expect(collection.item_count).toBe(2)
    const headers = { 'x-admin-token': site.adminToken }
    const admin = '/api/admin/media/'
    const review = await request.patch(admin + media.id, { headers, data: { moderation_status: 'rejected' } })
    expect(review.status()).toBe(200)
    expect((await request.delete(admin + other.id, { headers })).status()).toBe(204)
    const path = '/api/collections/' + collection.id
    const read = async () => (await request.get(path)).json()
    const detail = await read()
    expect(detail).toMatchObject({ items: [], item_count: 0 })
    const list = (await (await request.get('/api/collections')).json()).items
    expect(list[0].item_count).toBe(0)
    for (const { id } of [media, other]) {
      expect(JSON.stringify([list, detail])).not.toContain(id)
      const path = '/api/media/' + id
      expect((await request.get(path + '/comments')).status()).toBe(404)
      expect((await request.post(path + '/comments', { data: { body: 'x' } })).status()).toBe(404)
      expect((await request.put(path + '/like', { headers: { 'x-visitor-token': 'a'.repeat(32) } })).status()).toBe(404)
    }
    expect((await request.patch(admin + media.id, { headers, data: { moderation_status: 'approved' } })).status()).toBe(
      200,
    )
    await site.restart()
    expect((await read()).items).toEqual([])
  })
})

test('start a collection from a media preview and restore a collection-only backup', async ({
  page,
  request,
  browser,
  site,
}) => {
  await postImage(request, 'coast.png', { visibility: 'public' })
  await page.goto('/#gallery')
  await button(page, 'coast.png').click()
  await button(page, 'New collection').click()
  await expect(page.getByText('First item · coast.png')).toBeVisible()
  await collectionName(page).fill('Coast')
  await button(page, 'Create collection').click()
  await expect(page).toHaveURL(/\/c\//)
  await expect(cards(page)).toContainText('coast.png')
  await navigate(page, 'My uploads')
  const backup = await exportBackup(page)
  expect(backup.receipts).toEqual([])
  expect(backup.collections).toHaveLength(1)
  const other = await browser.newPage({ locale: 'en-US' })
  try {
    await other.goto(site.origin + '/#uploads')
    await importBackup(other, backup)
    await other.getByRole('link', { name: 'Coast' }).click()
    await expect(button(other, 'Edit collection')).toBeVisible()
    await expect(cards(other)).toContainText('coast.png')
  } finally {
    await other.close()
  }
})

test.describe('mixed receipt backups', () => {
  test.use({ mode: 'admin' })
  test('a rejected upload without links can be restored alongside a collection', async ({
    request,
    page,
    site,
    browser,
  }) => {
    const receipt = await postImage(request, 'withdrawn.png', { visibility: 'public' })
    await page.goto('/#uploads')
    await importBackup(page, { version: 1, origin: site.origin, receipts: [receipt] })
    await expect(cards(page)).toHaveCount(1)
    await create(page, 'Keep this set')
    const headers = { 'x-admin-token': site.adminToken }
    const review = await request.patch('/api/admin/media/' + receipt.media.id, {
      headers,
      data: { moderation_status: 'rejected' },
    })
    expect(review.status()).toBe(200)
    await navigate(page, 'My uploads')
    await button(page, 'Refresh details and links').click()
    await expect(cards(page)).toContainText('Rejected during review')
    const backup = await exportBackup(page)
    expect(backup.receipts[0].media).not.toHaveProperty('url')
    const other = await browser.newPage({ locale: 'en-US' })
    try {
      await other.goto(site.origin + '/#uploads')
      await importBackup(other, backup)
      await expect(cards(other)).toContainText('Rejected during review')
      await expect(cards(other).getByRole('link')).toHaveCount(0)
      await other.getByRole('link', { name: 'Keep this set' }).click()
      await expect(button(other, 'Edit collection')).toBeVisible()
    } finally {
      await other.close()
    }
  })
})
