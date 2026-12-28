import { readFile } from 'node:fs/promises'
import { expect, image, test, waitForAppShell } from './fixtures'
import { uploadImage } from './upload'

test('upload, gallery, clipboard formats, public delivery and no user deletion', async ({ page, request, site }) => {
  await page.goto('/')
  await expect(page.getByText('The public gallery is empty')).toBeVisible()
  const item = await uploadImage(page)
  const url = site.origin + '/i/' + item.id
  const variant = site.origin + '/v/' + item.id
  await page.reload()
  await expect(page.getByText('1 image', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Copy direct link' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(url)
  await page.getByRole('img', { name: item.display_name }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('img')).toHaveJSProperty('naturalWidth', 192)
  for (const [name, text] of [
    ['WebP variant', variant],
    ['Direct link', url],
    ['Markdown', `![${item.display_name}](${url})`],
    ['HTML', `<img src="${url}" alt="${item.display_name}" />`],
    ['BBCode', `[img]${url}[/img]`],
  ]) {
    await dialog.getByRole('button', { name, exact: true }).click()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(text)
  }
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  expect((await request.get(url, { maxRedirects: 0 })).status()).toBe(200)
  expect((await (await request.get(url)).body()).equals(await readFile(image))).toBe(true)
  const webp = await request.get(variant)
  expect(webp.headers()['content-type']).toBe('image/webp')
  expect((await webp.body()).toString('ascii', 8, 12)).toBe('WEBP')
  expect((await request.get(variant + '?q=0')).status()).toBe(400)
  const width = await page.evaluate(async (src) => {
    const img = new Image()
    img.src = src
    await img.decode()
    return img.naturalWidth
  }, variant + '?w=64&f=png')
  expect(width).toBe(64)
  await expect(page.getByRole('button', { name: /Delete/ })).toHaveCount(0)
  expect((await request.delete('/api/media/' + item.id)).status()).toBe(405)
  expect((await request.delete('/api/media')).status()).toBe(405)
  expect((await request.delete('/api/admin/media/' + item.id)).status()).toBe(404)
  await page.reload()
  await expect(page.getByRole('article')).toContainText(item.display_name)
})

test.describe('signed delivery', () => {
  test.use({ mode: 'signed' })

  test('localized expiry and exact signed paths survive copying without caching', async ({ page, site }) => {
    await page.goto('/')
    await expect(page.getByText('The public gallery is empty')).toBeVisible()
    await waitForAppShell(page)
    const item = await uploadImage(page)
    await page.getByLabel('Language').selectOption('zh')
    await page.getByRole('img', { name: item.display_name }).click()
    await expect(page.getByRole('dialog')).toContainText('链接有效至')
    for (const [label, path] of [
      ['直链', item.url],
      ['WebP 变体', item.variant_url!],
    ]) {
      await page.getByRole('button', { name: label, exact: true }).click()
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(site.origin + path)
      const result = await page.evaluate(async (url) => {
        const response = await fetch(url)
        return { status: response.status, cache: response.headers.get('cache-control') }
      }, path)
      expect(result).toEqual({ status: 200, cache: 'private, no-store' })
    }
    const cachedImage = await page.evaluate(async () => {
      for (const name of await caches.keys()) {
        const keys = await (await caches.open(name)).keys()
        if (keys.some((request) => /^\/(api|i|v)\//.test(new URL(request.url).pathname))) return true
      }
      return false
    })
    expect(cachedImage).toBe(false)
  })
})
