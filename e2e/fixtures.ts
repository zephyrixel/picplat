import { expect, test as base } from '@playwright/test'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, mkdtemp, rm, symlink } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import getPort from 'get-port'
import S3TestServer from 's3-test-server'

type Mode = 'open' | 'unconfigured' | 'account' | 'signed'
type Site = { origin: string; username: string; password: string; s3?: S3TestServer }
export const bucket = 'pictures'
export const image = resolve('web/public/icon-192.png')
const host = '127.0.0.1'
const binary = resolve(
  process.env.CARGO_TARGET_DIR ?? 'target',
  'debug',
  process.platform === 'win32' ? 'picplat.exe' : 'picplat',
)

export const test = base.extend<{ mode: Mode; site: Site }>({
  mode: ['open', { option: true }],
  site: async ({ mode }, use) => {
    const cwd = await mkdtemp(join(tmpdir(), 'picplat-e2e-'))
    const username = 'photographer'
    const password = randomUUID()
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
            configureBuckets: [{ name: bucket, acl: mode === 'signed' ? 'private' : 'public-read' }],
            accessKeyId,
            secretAccessKey,
          })
    try {
      // The process sees only this test's SQLite files and settings, never the workspace .env.
      await mkdir(join(cwd, 'web'))
      await symlink(resolve('web/dist'), join(cwd, 'web/dist'), 'junction')
      const storage = await s3?.run()
      const port = await getPort({ host })
      const origin = `http://${host}:${port}`
      const app = spawn(binary, [], {
        cwd,
        env: {
          HOST: host,
          PORT: String(port),
          HOME: cwd,
          AWS_EC2_METADATA_DISABLED: 'true',
          ...(storage && {
            S3_BUCKET: bucket,
            S3_ENDPOINT: storage.endpoint,
            AWS_ACCESS_KEY_ID: accessKeyId,
            AWS_SECRET_ACCESS_KEY: secretAccessKey,
          }),
          ...(mode === 'account' && {
            AUTH_ENABLED: 'true',
            AUTH_ADMIN_USERNAME: username,
            AUTH_ADMIN_PASSWORD: password,
          }),
          ...(mode === 'signed' && { LINK_SIGNING_KEY: randomUUID() }),
        },
        stdio: ['ignore', 'ignore', 'inherit'],
      })
      const exited = once(app, 'exit')
      try {
        await expect
          .poll(
            async () => {
              const health = await fetch(origin + '/api/health').catch(() => null)
              return health?.status
            },
            { timeout: 12000, message: 'Picplat startup and storage readiness' },
          )
          .toBe(200)
        await use({ origin, username, password, s3 })
      } finally {
        app.kill()
        await exited
      }
    } finally {
      await s3?.close()
      await rm(cwd, { recursive: true, force: true })
    }
  },
  baseURL: async ({ site }, use) => use(site.origin),
})

export { expect }
