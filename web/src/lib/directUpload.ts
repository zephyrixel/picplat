import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { fileTypeFromBuffer } from 'file-type/core'
import { requestJson, type UploadPolicy } from '../api'
import type { UploadOptions, UploadReceipt } from '../types'
import { ApiError } from './apiError'
import { mediaFormats } from './mediaFormats'
import { mediaPreview } from './queuePreview'
import { stripExif } from './stripExif'
import { multipartProgress } from './uploadQueuePersistence'

type SignedPut = { url: string; headers: Record<string, string> }
type Ticket = {
  upload_id: string
  chunk_size: number
  puts: (SignedPut | null)[]
  preview: SignedPut | null
}

async function sniff(file: Blob) {
  const bytes = new Uint8Array(await file.slice(0, 65536).arrayBuffer())
  const type = await fileTypeFromBuffer(bytes).catch(() => undefined)
  const aliases: Record<string, string> = {
    'image/apng': 'image/png',
    'image/x-icon': 'image/vnd.microsoft.icon',
    'audio/x-wav': 'audio/wav',
    'audio/x-m4a': 'audio/mp4',
    'audio/x-flac': 'audio/flac',
    'audio/x-matroska': 'audio/matroska',
    'video/x-matroska': 'video/matroska',
    'video/x-m4v': 'video/mp4',
    'audio/webm': 'video/webm',
    'application/ogg': 'audio/ogg',
  }
  if (type) {
    const mime = aliases[type.mime] ?? type.mime
    if (mime in mediaFormats) return mime
  }
  const text = new TextDecoder().decode(bytes)
  if (/^\s*(?:<\?xml[^>]*>\s*)?(?:<!--[\s\S]*?-->\s*)*<svg(?:\s|>)/.test(text)) return 'image/svg+xml'
  throw new ApiError('unsupported')
}

// The outer digest and S3 part digests share one bounded pass over the Blob.
async function hashes(file: Blob, chunkSize: number, multipart: boolean, signal: AbortSignal) {
  const whole = sha256.create()
  const parts: string[] = []
  for (let start = 0; start < file.size; start += chunkSize) {
    const part = multipart ? sha256.create() : undefined
    const end = Math.min(start + chunkSize, file.size)
    for (let offset = start; offset < end; offset += 1024 * 1024) {
      signal.throwIfAborted()
      const bytes = new Uint8Array(await file.slice(offset, Math.min(offset + 1024 * 1024, end)).arrayBuffer())
      whole.update(bytes)
      part?.update(bytes)
    }
    if (part) parts.push(bytesToHex(part.digest()))
  }
  return { sha256: bytesToHex(whole.digest()), parts }
}

async function thumbnail(source: Blob, max: number) {
  const bitmap = await createImageBitmap(source)
  try {
    const canvas = document.createElement('canvas')
    const scale = Math.min(1, max / Math.max(bitmap.width, bitmap.height))
    canvas.width = Math.max(1, Math.round(bitmap.width * scale))
    canvas.height = Math.max(1, Math.round(bitmap.height * scale))
    canvas.getContext('2d')!.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
    const result = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/webp', 0.85))
    if (result?.type === 'image/webp' && result.size <= 2 * 1024 * 1024) return result
  } finally {
    bitmap.close()
  }
}

function put(target: SignedPut, body: Blob, signal: AbortSignal, progress: (loaded: number) => void) {
  return new Promise<void>((resolve, reject) => {
    signal.throwIfAborted()
    const xhr = new XMLHttpRequest()
    xhr.open('PUT', target.url)
    for (const [name, value] of Object.entries(target.headers)) xhr.setRequestHeader(name, value)
    const abort = () => xhr.abort()
    xhr.upload.onprogress = (event) => progress(event.loaded)
    xhr.onloadend = () => signal.removeEventListener('abort', abort)
    xhr.onabort = () => reject(new DOMException('', 'AbortError'))
    xhr.onerror = () => reject(new ApiError('network'))
    xhr.onload = () => {
      // A parallel upload or an earlier attempt can have won If-None-Match.
      // Finalize still verifies the stored digest, length, type and prefix.
      if (xhr.status === 412 || (xhr.status >= 200 && xhr.status < 300)) resolve()
      else reject(ApiError.fromStatus(xhr.status))
    }
    signal.addEventListener('abort', abort, { once: true })
    xhr.send(body)
  })
}

export async function directUpload(
  file: File,
  options: UploadOptions,
  policy: UploadPolicy,
  onProgress: (progress: number) => void,
  signal = new AbortController().signal,
): Promise<UploadReceipt> {
  const mime = await sniff(file)
  const kind = mime.split('/')[0]
  const limit =
    kind === 'video'
      ? policy.max_video_upload_bytes
      : kind === 'audio'
        ? policy.max_audio_upload_bytes
        : policy.max_upload_bytes
  const chunk = policy.multipart_chunk_bytes
  if (!chunk || !Number.isSafeInteger(chunk) || chunk < 1) throw new ApiError('invalidResponse')
  if (file.size > limit) throw new ApiError('limit')
  const source = await stripExif(file, mime, signal).catch((error) => {
    signal.throwIfAborted()
    if (error instanceof RangeError) throw new ApiError('unsupported')
    throw error
  })
  const multipart = source.size >= policy.multipart_threshold_bytes && source.size > chunk
  const max = policy.thumbnail_max_dimension ?? 640
  const { image, ...metadata } =
    kind === 'video' || kind === 'audio' ? await mediaPreview(source, kind, signal, max) : { image: source }
  const preview = image ? await thumbnail(image, max).catch(() => undefined) : undefined
  const content = await hashes(source, chunk, multipart, signal)
  // Parallel workers and tabs can otherwise PUT the same file before the
  // first finalize commits. Conditional PUT also covers independent clients.
  async function transfer() {
    const progress = multipartProgress(file, options)
    const post = <T>(path: string, data: unknown) =>
      requestJson<T>('/api/upload/' + path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(data),
        signal,
      })
    const ticket = await post<Ticket | { receipt: UploadReceipt }>('prepare', {
      visibility: options.visibility,
      tags: options.tags,
      display_name: file.name,
      content_type: mime,
      size: source.size,
      ...metadata,
      ...content,
      preview: preview && {
        sha256: bytesToHex(sha256(new Uint8Array(await preview.arrayBuffer()))),
        size: preview.size,
      },
      upload_id: progress.uploadId,
    })
    if ('receipt' in ticket) {
      progress.clear()
      onProgress(100)
      return ticket.receipt
    }
    progress.save(ticket.upload_id)
    const total = source.size + (preview?.size ?? 0)
    let sent = 0
    const report = (loaded: number) => onProgress(Math.floor((99 * (sent + loaded)) / total))
    for (const [index, target] of ticket.puts.entries()) {
      const body = multipart ? source.slice(index * ticket.chunk_size, (index + 1) * ticket.chunk_size) : source
      if (target) await put(target, body, signal, report)
      sent += body.size
      report(0)
    }
    if (preview && ticket.preview) await put(ticket.preview, preview, signal, report)
    const receipt = await post<UploadReceipt>('finalize', { upload_id: ticket.upload_id })
    progress.clear()
    onProgress(100)
    return receipt
  }
  if (navigator.locks) return navigator.locks.request('picplat-upload:' + content.sha256, { signal }, transfer)
  return transfer()
}
