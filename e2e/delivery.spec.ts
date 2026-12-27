import { readFile } from 'node:fs/promises'
import { expect, image, test } from './fixtures'
import { uploadImage } from './upload'

test('upload, gallery, clipboard formats, public delivery and deletion', async ({ page, request, site }) => {
  await page.goto('/')
  await expect(page.getByText('Your gallery is empty')).toBeVisible()
  const item = await uploadImage(page)
  const url = site.origin + '/i/' + item.key
  const variant = site.origin + '/v/' + item.key
  await page.reload()
  await expect(page.getByText('1 image', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Copy direct link' }).click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(url)
  await page.getByRole('img', { name: item.key }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('img')).toHaveJSProperty('naturalWidth', 192)
  for (const [name, text] of [
    ['WebP variant', variant],
    ['Direct link', url],
    ['Markdown', `![${item.key}](${url})`],
    ['HTML', `<img src="${url}" alt="${item.key}" />`],
    ['BBCode', `[img]${url}[/img]`],
  ]) {
    await dialog.getByRole('button', { name, exact: true }).click()
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(text)
  }
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  expect((await request.get(url, { maxRedirects: 0 })).status()).toBe(307)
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
  await page.getByRole('checkbox', { name: 'Select ' + item.key }).check()
  await page.getByRole('button', { name: 'Delete selected' }).click()
  await expect(page.getByText('Your gallery is empty')).toBeVisible()
  await page.reload()
  await expect(page.getByText('Your gallery is empty')).toBeVisible()
})

test.describe('signed delivery', () => {
  test.use({ mode: 'signed' })

  test('localized expiry and exact signed paths survive copying without caching', async ({ page, site }) => {
    await page.goto('/')
    await expect(page.getByText('Your gallery is empty')).toBeVisible()
    await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true)
    const item = await uploadImage(page)
    await page.getByLabel('Language').selectOption('zh')
    await page.getByRole('img', { name: item.key }).click()
    await expect(page.getByRole('dialog')).toContainText('链接有效至')
    for (const [label, path] of [
      ['直链', item.url],
      ['WebP 变体', item.variant_url!],
    ]) {
      await page.getByRole('button', { name: label, exact: true }).click()
      await expect
        .poll(() => page.evaluate(async (url) => (await navigator.clipboard.readText()) === url, site.origin + path))
        .toBe(true)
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
