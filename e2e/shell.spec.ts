import { expect, image, test, waitForAppShell } from './fixtures'

test.use({ mode: 'unconfigured' })

test('no S3: live health, localized 503s, persistent language and failed queue', async ({ page, request }) => {
  const health = await request.get('/api/health')
  expect(health.status()).toBe(200)
  expect(health.headers()['cache-control']).toBe('private, no-store')
  expect(await health.json()).toMatchObject({
    status: 'ok',
    storage_configured: false,
    storage_mode: 'unconfigured',
    storage_ready: { ready: false },
  })
  expect((await request.get('/api/media')).status()).toBe(503)
  await page.goto('/')
  await expect(page).toHaveTitle('Picplat · Media hosting')
  await expect(page.getByRole('alert')).toContainText('S3 is not configured')
  await page.locator('input[type=file]').setInputFiles(image)
  const upload = page.waitForResponse('**/api/upload')
  await page.getByRole('button', { name: 'Start upload' }).click()
  expect((await upload).status()).toBe(503)
  await expect(page.locator('.queue')).toContainText('S3 is not configured')
  await page.getByLabel('Language').selectOption('zh')
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
  await expect(page.getByRole('alert')).toContainText('S3 未配置')
  await expect(page.locator('.queue')).toContainText('S3 未配置')
  await expect(page.getByText('icon-192.png 上传失败')).toBeVisible()
  await page.reload()
  await expect(page).toHaveTitle('Picplat · 媒体托管')
  await expect(page.getByLabel('语言')).toHaveValue('zh')
  await expect(page.getByRole('button', { name: '重试' })).toBeVisible()
  await page.getByLabel('语言').selectOption('en')
  await expect(page.locator('.queue')).toContainText('S3 is not configured')
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
})

test('installable shell works offline, reconnects and never handles data navigations', async ({
  page,
  context,
  request,
}) => {
  await page.goto('/')
  const manifestPath = await page.locator('link[rel=manifest]').getAttribute('href')
  const manifest = await (await request.get(manifestPath!)).json()
  expect(manifest).toMatchObject({ name: 'Picplat', start_url: '/', display: 'standalone', scope: '/' })
  for (const size of [192, 512]) {
    const icon = manifest.icons.find((entry: { sizes: string }) => entry.sizes === `${size}x${size}`)
    const dimensions = await page.evaluate(async (src) => {
      const img = new Image()
      img.src = src
      await img.decode()
      return [img.naturalWidth, img.naturalHeight]
    }, icon.src)
    expect(dimensions).toEqual([size, size])
  }
  await waitForAppShell(page)
  const cdp = await context.newCDPSession(page)
  expect((await cdp.send('Page.getAppManifest')).errors).toEqual([])
  expect((await cdp.send('Page.getInstallabilityErrors')).installabilityErrors).toEqual([])
  await cdp.detach()
  await context.setOffline(true)
  await page.reload()
  await expect(page.getByRole('status')).toContainText('You’re offline')
  await expect(page.getByRole('heading', { name: 'Public gallery' })).toHaveCount(0)
  await page.goto('/?installed=1')
  await page.getByLabel('Language').selectOption('zh')
  await expect(page.getByRole('status')).toContainText('当前已离线')
  await page.locator('input[type=file]').setInputFiles(image)
  const start = page.getByRole('button', { name: '开始上传' })
  await expect(start).toBeDisabled()
  await context.setOffline(false)
  await expect(start).toBeEnabled()
  await expect(page.getByRole('alert')).toContainText('S3 未配置')
  for (const path of ['/api/media', '/i/sample.png', '/v/sample.png?w=50']) {
    const response = await page.goto(path)
    expect(response?.status()).toBe(503)
    expect(response?.headers()['content-type']).toContain('application/json')
    await page.goto('/')
  }
  const cached = await page.evaluate(async () => {
    const entries = await Promise.all((await caches.keys()).map(async (name) => (await caches.open(name)).keys()))
    return entries.flat().map((entry) => new URL(entry.url).pathname)
  })
  expect(cached).toContain('/index.html')
  expect(
    cached.every((path) => /^\/(assets\/|index\.html|registerSW\.js|manifest\.webmanifest|[^/]+\.png$)/.test(path)),
  ).toBe(true)
})

test.describe('mobile', () => {
  test.use({ locale: 'zh-CN', viewport: { width: 375, height: 760 }, isMobile: true, hasTouch: true })
  test('browser language and mobile controls', async ({ page }) => {
    await page.goto('/')
    await expect(page.getByRole('heading', { name: '公共图库' })).toBeVisible()
    await page.locator('input[type=file]').setInputFiles(image)
    await expect(page.getByLabel('在公共图库展示')).not.toBeChecked()
    await page.getByLabel('语言').selectOption('en')
    await expect(page.getByLabel('Show in public gallery')).toBeVisible()
    await expect(page.getByLabel('Search by file or tag')).toBeVisible()
    await expect(page.getByRole('button', { name: 'Start upload' })).toBeEnabled()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  })
})
