import * as v from 'valibot'
import { mediaKinds, type CollectionReceipt, type UploadReceipt } from '../types'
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

const token = v.pipe(v.string(), v.regex(/^[A-Za-z0-9_-]{43}$/))
const receiptSchema = v.pipe(
  v.object({
    management_token: token,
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
      like_count: v.optional(integer, 0),
      comment_count: v.optional(integer, 0),
      width: v.nullable(integer),
      height: v.nullable(integer),
      expires_at: v.optional(v.pipe(integer, v.maxValue(8640000000000))),
      // Pending and rejected receipts have no delivery links.
      url: v.optional(v.string(), ''),
      download_url: v.optional(v.string(), ''),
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
    if (media.moderation_status === 'approved') {
      media.url = deliveryPath(media.url, path)
      media.download_url = deliveryPath(media.download_url, path)
    } else if (media.url || media.download_url || media.thumbnail_url || media.preview_url || media.variant_url) {
      throw new Error('Unapproved media cannot have delivery links')
    }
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
    collections: v.optional(
      v.array(
        v.object({
          id: v.pipe(v.string(), v.uuid()),
          title: v.pipe(
            v.string(),
            v.check((title) => !!title.trim() && Array.from(title).length <= 120 && !/\p{Cc}/u.test(title)),
          ),
          management_token: token,
        }),
      ),
      [],
    ),
  })
  return v.parse(schema, JSON.parse(await file.text()))
}

export function downloadBackup(receipts: UploadReceipt[], collections: CollectionReceipt[]) {
  const data = JSON.stringify(
    { version: 1, origin: location.origin, receipts, collections: collections.length ? collections : undefined },
    null,
    2,
  )
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([data], { type: 'application/json' }))
  link.download = 'picplat-' + new Date().toISOString().slice(0, 10) + '.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 1000)
}
