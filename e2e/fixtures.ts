import { expect, test as base, type Page } from '@playwright/test'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, mkdtemp, readFile, rm, symlink } from 'node:fs/promises'
import { DatabaseSync } from 'node:sqlite'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import getPort from 'get-port'
import S3TestServer from 's3-test-server'

type Mode = 'open' | 'unconfigured' | 'admin' | 'signed'
export const legacyKey = 'users/3/2026/12/26/16c55a85-ec9f-4782-991d-90c43823f15d-beach.png'
export const legacyRenamed = '2026/12/25/c9843142-f4bf-4baf-950b-66b65ce95bf5-day.png'

async function legacyCatalog(catalog: string, s3: S3TestServer) {
  const db = new DatabaseSync(catalog)
  db.exec(`
    CREATE TABLE media (key TEXT PRIMARY KEY, filename TEXT, uploaded_at TEXT, moderation_status TEXT);
    CREATE TABLE tags (id INTEGER PRIMARY KEY, name TEXT);
    CREATE TABLE media_tags (media_key TEXT REFERENCES media(key), tag_id INTEGER REFERENCES tags(id));
    CREATE INDEX media_tags_tag_idx ON media_tags(tag_id);
    INSERT INTO media VALUES ('${legacyKey}', '16c55a85-ec9f-4782-991d-90c43823f15d-beach.png', '2026-12-26T12:00:00Z', 'approved');
    INSERT INTO media VALUES ('${legacyRenamed}', '手动改名.png', '2026-12-25T12:00:00Z', 'approved');
    INSERT INTO media VALUES ('blocked.png', 'blocked.png', '2026-12-26T12:00:00Z', 'rejected');
    INSERT INTO tags VALUES (1, '海');
    INSERT INTO media_tags VALUES ('${legacyRenamed}',1);
  `)
  db.close()
  const body = await readFile(image)
  await s3.putObjects(
    bucket,
    [legacyKey, legacyRenamed, 'blocked.png', 'older.png', '_index/sha256/not-media', '_thumbs/older.png.webp'].map(
      (key) => ({ key, body, contentType: 'image/png' }),
    ),
  )
}

type Site = {
  origin: string
  adminToken: string
  catalog: string
  s3?: S3TestServer
  restart: (before?: () => Promise<void>) => Promise<void>
}
export const bucket = 'pictures'
export const image = resolve('web/public/icon-192.png')
const host = '127.0.0.1'
const binary = resolve(
  process.env.CARGO_TARGET_DIR ?? 'target',
  'debug',
  process.platform === 'win32' ? 'picplat.exe' : 'picplat',
)

export const test = base.extend<{ mode: Mode; site: Site; legacy: boolean; settings: Record<string, string> }>({
  mode: ['open', { option: true }],
  settings: [{}, { option: true }],
  legacy: [false, { option: true }],
  site: async ({ mode, settings, legacy }, use) => {
    const cwd = await mkdtemp(join(tmpdir(), 'picplat-e2e-'))
    const catalog = join(cwd, 'catalog.sqlite')
    const adminToken = randomUUID()
    const accessKeyId = randomUUID().replaceAll('-', '')
    const secretAccessKey = randomUUID()
    const s3 =
      mode === 'unconfigured'
        ? undefined
        : new S3TestServer({
            address: host,
            port: 0,
            silent: true,
            directory: join(cwd, 's3'),
            configureBuckets: [{ name: bucket, acl: 'private' }],
            accessKeyId,
            secretAccessKey,
          })
    let stop = async () => {}
    try {
      await mkdir(join(cwd, 'web'))
      await symlink(resolve('web/dist'), join(cwd, 'web/dist'), 'junction')
      const storage = await s3?.run()
      if (s3) {
        // s3-test-server 2.2 loses the new body on unversioned overwrites.
        // Its fixture API has no versioning option, so configure the backing test store.
        const store = (
          s3 as S3TestServer & {
            store: { putBucketConfig(bucket: string, name: string, value: string): Promise<void> }
          }
        ).store
        await store.putBucketConfig(bucket, 'versioning', 'Enabled')
        if (legacy) await legacyCatalog(catalog, s3)
      }
      const port = await getPort({ host })
      const origin = `http://${host}:${port}`
      const env = {
        HOST: host,
        PORT: String(port),
        HOME: cwd,
        RUST_LOG: 'picplat=info',
        CATALOG_DB_PATH: catalog,
        AWS_EC2_METADATA_DISABLED: 'true',
        ...(storage && {
          S3_BUCKET: bucket,
          S3_ENDPOINT: storage.endpoint,
          AWS_ACCESS_KEY_ID: accessKeyId,
          AWS_SECRET_ACCESS_KEY: secretAccessKey,
        }),
        ...(mode === 'admin' && { ADMIN_TOKEN: adminToken }),
        ...(mode === 'signed' && { LINK_SIGNING_KEY: randomUUID() }),
        ...settings,
      }
      const restart: Site['restart'] = async (before) => {
        await stop()
        await before?.()
        const app = spawn(binary, [], { cwd, env, stdio: ['ignore', 'pipe', 'inherit'] })
        const exited = once(app, 'exit')
        stop = async () => {
          app.kill()
          await exited
        }
        const lines = createInterface({ input: app.stdout })
        const ready = new Promise<void>((resolve, reject) => {
          lines.on('line', (line) => {
            if (line.includes('picplat server listening')) resolve()
            if (line.includes('"level":"ERROR"')) console.error(line)
          })
          lines.once('close', () => reject(new Error('Picplat exited during startup')))
        })
        await ready
        expect((await fetch(origin + '/api/health')).status).toBe(200)
      }
      await restart()
      await use({ origin, adminToken, catalog, s3, restart })
    } finally {
      await stop()
      await s3?.close()
      await rm(cwd, { recursive: true, force: true })
    }
  },
  baseURL: async ({ site }, use) => use(site.origin),
})

export async function waitForAppShell(page: Page) {
  const controlled = await page.evaluate(async () => {
    const sw = navigator.serviceWorker
    await sw.ready
    if (!sw.controller)
      await new Promise<void>((resolve) => sw.addEventListener('controllerchange', () => resolve(), { once: true }))
    return !!sw.controller
  })
  expect(controlled).toBe(true)
}

export { expect }
