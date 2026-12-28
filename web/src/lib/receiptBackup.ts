import * as v from 'valibot'
import { mediaKinds, type UploadReceipt } from '../types'
import { mediaFormats } from './mediaFormats'
import { validName, validTags } from './metadata'

const integer = v.pipe(v.number(), v.safeInteger(), v.minValue(0))

// A backup is untrusted. Accept only the delivery routes for this specific media ID.
// The server may use an absolute PUBLIC_BASE_URL. Imported copies use this site's
// equivalent path so opening a backup can never load an arbitrary external resource.
function deliveryPath(value: string, path: string) {
  const url = new URL(value, location.origin)
  if (
    !['https:', 'http:'].includes(url.protocol) ||
    !url.pathname.endsWith(path) ||
    (!value.startsWith(path) && !/^https?:\/\//i.test(value)) ||
    url.username ||
    url.password ||
    url.hash ||
    !/^[?&=\w-]*$/.test(url.search)
  ) {
    throw new Error('Invalid delivery URL')
  }
  return path + url.search
}

const receiptSchema = v.pipe(
  v.object({
    management_token: v.pipe(v.string(), v.regex(/^[A-Za-z0-9_-]{43}$/)),
    media: v.object({
      id: v.pipe(v.string(), v.uuid()),
      display_name: v.pipe(v.string(), v.check(validName)),
      visibility: v.picklist(['unlisted', 'public']),
      tags: v.pipe(v.array(v.string()), v.check(validTags)),
      created_at: v.pipe(
        v.string(),
        v.isoTimestamp(),
        v.check((date) => Number.isFinite(Date.parse(date))),
      ),
      moderation_status: v.picklist(['approved', 'pending', 'rejected']),
      content_type: v.picklist(Object.keys(mediaFormats)),
      kind: v.optional(v.picklist(mediaKinds), 'image'),
      duration: v.optional(v.nullable(v.pipe(v.number(), v.finite(), v.minValue(0))), null),
      size: integer,
      width: v.nullable(integer),
      height: v.nullable(integer),
      expires_at: v.optional(v.pipe(integer, v.maxValue(8640000000000))),
      url: v.string(),
      download_url: v.string(),
      thumbnail_url: v.optional(v.string()),
      variant_url: v.optional(v.string()),
      preview_url: v.optional(v.string()),
      transcode_status: v.optional(
        v.object({
          status: v.picklist(['pending', 'running', 'succeeded', 'failed']),
          attempts: integer,
        }),
      ),
    }),
  }),
  v.check(({ media }) => media.content_type.startsWith(media.kind + '/')),
  v.transform((receipt): UploadReceipt => {
    const media = receipt.media
    const path = '/i/' + media.id
    media.url = deliveryPath(media.url, path)
    media.download_url = deliveryPath(media.download_url, path)
    if (media.thumbnail_url !== undefined) media.thumbnail_url = deliveryPath(media.thumbnail_url, path)
    if (media.preview_url !== undefined) media.preview_url = deliveryPath(media.preview_url, path)
    if (media.variant_url !== undefined) media.variant_url = deliveryPath(media.variant_url, '/v/' + media.id)
    return receipt
  }),
)

export function parseReceipt(value: string) {
  return v.parse(receiptSchema, JSON.parse(value))
}

export async function readBackup(file: File) {
  const schema = v.object({
    version: v.literal(1),
    origin: v.literal(location.origin),
    receipts: v.array(receiptSchema),
  })
  return v.parse(schema, JSON.parse(await file.text())).receipts
}

export function downloadBackup(receipts: UploadReceipt[]) {
  const data = JSON.stringify({ version: 1, origin: location.origin, receipts }, null, 2)
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([data], { type: 'application/json' }))
  link.download = 'picplat-' + new Date().toISOString().slice(0, 10) + '.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 1000)
}
