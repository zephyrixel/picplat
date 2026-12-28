import { multipartProgress } from './lib/uploadQueuePersistence'
import { ApiError, isAborted } from './lib/apiError'
import { fileKind } from './lib/mediaFormats'
import type { Page, MediaItem, MediaChanges, UploadOptions, UploadReceipt, SortMode } from './types'

export async function request(path: string, init?: RequestInit) {
  const response = await fetch(path, { ...init, cache: 'no-store' }).catch((error) => {
    if (init?.signal?.aborted) throw error
    throw new ApiError('network')
  })
  if (!response.ok) throw ApiError.fromStatus(response.status)
  return response
}

export async function requestJson<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await request(path, init)
  return response.json().catch(() => {
    throw new ApiError('invalidResponse')
  })
}

const mediaPath = (id: string) => '/api/media/' + encodeURIComponent(id)

export function getMedia(id: string, receipt?: UploadReceipt) {
  return requestJson<MediaItem>(mediaPath(id), receipt ? managementOptions(receipt) : undefined)
}

// Keep token-bearing requests on this origin, including after redirects.
export function managementOptions(receipt: { management_token: string }) {
  return { headers: { 'X-Management-Token': receipt.management_token }, redirect: 'error' } as const
}

export function updateMedia(receipt: UploadReceipt, changes: MediaChanges) {
  const options = managementOptions(receipt)
  return requestJson<MediaItem>(mediaPath(receipt.media.id), {
    ...options,
    method: 'PATCH',
    headers: { ...options.headers, 'Content-Type': 'application/json' },
    body: JSON.stringify(changes),
  })
}

export async function deleteMedia(receipt: UploadReceipt) {
  await request(mediaPath(receipt.media.id), { ...managementOptions(receipt), method: 'DELETE' })
}

export async function report(id: string, reason: string, kind: 'media' | 'comments') {
  await request('/api/' + kind + '/' + encodeURIComponent(id) + '/report', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ reason }),
  })
}

export type UploadPolicy = {
  direct_upload?: boolean
  multipart_chunk_bytes?: number
  thumbnail_max_dimension?: number
  multipart_threshold_bytes: number
  max_upload_bytes: number
  max_video_upload_bytes: number
  max_audio_upload_bytes: number
}

let uploadPolicy: Promise<UploadPolicy> | undefined

function validPolicy(value: unknown): value is UploadPolicy {
  if (!value || typeof value !== 'object') return false
  const policy = value as Partial<UploadPolicy>
  const threshold = policy.multipart_threshold_bytes
  const limits = [policy.max_upload_bytes, policy.max_video_upload_bytes, policy.max_audio_upload_bytes]
  return (
    typeof threshold === 'number' &&
    Number.isSafeInteger(threshold) &&
    threshold >= 0 &&
    limits.every((entry) => typeof entry === 'number' && Number.isSafeInteger(entry) && entry > 0)
  )
}

function loadUploadPolicy() {
  if (!uploadPolicy) {
    uploadPolicy = requestJson<UploadPolicy>('/api/health')
      .then((value) => {
        if (!validPolicy(value)) throw new ApiError('invalidResponse')
        return value
      })
      .catch((error) => {
        // A failed policy request must not silently switch the data path.
        uploadPolicy = undefined
        throw error
      })
  }
  return uploadPolicy
}

export async function uploadFile(
  file: File,
  options: UploadOptions,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<UploadReceipt> {
  const policy = await loadUploadPolicy()
  if (policy.direct_upload) {
    const { directUpload } = await import('./lib/directUpload')
    return directUpload(file, options, policy, onProgress, signal)
  }
  const kind = fileKind(file)
  const max =
    kind === 'video'
      ? policy.max_video_upload_bytes
      : kind === 'audio'
        ? policy.max_audio_upload_bytes
        : policy.max_upload_bytes
  if (file.size > max) throw new ApiError('limit')
  if (file.size >= policy.multipart_threshold_bytes) {
    return uploadMultipartFile(file, options, onProgress, signal)
  }
  return new Promise((resolve, reject) => {
    const body = new FormData()
    body.append('file', file)
    body.append('display_name', file.name)
    body.append('visibility', options.visibility)
    body.append('tags', JSON.stringify(options.tags))
    const xhr = new XMLHttpRequest()
    xhr.open('POST', '/api/upload')
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(Math.round((event.loaded / event.total) * 100))
    }
    const cleanup = () => signal?.removeEventListener('abort', abort)
    const abort = () => xhr.abort()
    xhr.onload = () => {
      cleanup()
      if (xhr.status < 200 || xhr.status >= 300) return reject(ApiError.fromStatus(xhr.status))
      try {
        resolve(JSON.parse(xhr.responseText) as UploadReceipt)
      } catch {
        reject(new ApiError('invalidResponse'))
      }
    }
    xhr.onerror = () => {
      cleanup()
      reject(new ApiError('network'))
    }
    xhr.onabort = () => {
      cleanup()
      reject(new DOMException('', 'AbortError'))
    }
    signal?.throwIfAborted()
    signal?.addEventListener('abort', abort, { once: true })
    xhr.send(body)
  })
}

type MultipartPart = { part_number: number; etag: string; size?: number }
type MultipartSession = { upload_id: string; chunk_size: number; parts?: MultipartPart[] }
const multipartPath = (id: string) => '/api/upload/multipart/' + encodeURIComponent(id)

async function uploadMultipartFile(
  file: File,
  { visibility, tags }: UploadOptions,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<UploadReceipt> {
  const progress = multipartProgress(file, { visibility, tags })
  let session: MultipartSession | undefined
  if (progress.uploadId) {
    try {
      session = await requestJson<MultipartSession>(multipartPath(progress.uploadId), { signal })
    } catch (error) {
      // A network failure must not discard a valid session.
      if (!(error instanceof ApiError && error.code === 'missing')) throw error
      progress.clear()
    }
  }
  if (!session) {
    session = await requestJson<MultipartSession>('/api/upload/multipart', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ display_name: file.name, visibility, tags, size: file.size }),
      signal,
    })
    progress.save(session.upload_id)
  }
  const path = multipartPath(session.upload_id)
  const chunkSize = session.chunk_size
  if (!Number.isSafeInteger(chunkSize) || chunkSize <= 0) throw new ApiError('invalidResponse')
  const parts = new Map<number, MultipartPart>((session.parts || []).map((part) => [part.part_number, part]))
  const count = Math.ceil(file.size / chunkSize)
  onProgress(Math.round((parts.size / count) * 100))
  try {
    for (let index = 0; index < count; index += 1) {
      signal?.throwIfAborted()
      const partNumber = index + 1
      if (parts.has(partNumber)) continue
      const chunk = file.slice(index * chunkSize, Math.min(file.size, (index + 1) * chunkSize))
      const result = await requestJson<MultipartPart>(`${path}/parts/${partNumber}`, {
        method: 'POST',
        headers: { 'content-type': 'application/octet-stream' },
        body: chunk,
        signal,
      })
      parts.set(partNumber, result)
      onProgress(Math.round((parts.size / count) * 100))
    }
    const result = await requestJson<UploadReceipt>(path + '/complete', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ parts: Array.from(parts.values()).sort((a, b) => a.part_number - b.part_number) }),
      signal,
    })
    progress.clear()
    onProgress(100)
    return result
  } catch (error) {
    if (isAborted(error, signal)) {
      // Best effort. The server expires abandoned uploads even when offline.
      void request(path, { method: 'DELETE' }).catch(() => {})
      progress.clear()
    }
    throw error
  }
}

export function listPage<T>(
  kind: string,
  {
    query = '',
    sort = 'newest',
    cursor,
    limit = 40,
    tag,
  }: {
    query?: string
    sort?: SortMode
    cursor?: string
    limit?: number
    tag?: string
  } = {},
): Promise<Page<T>> {
  const params = new URLSearchParams({ sort, limit: String(limit) })
  if (query) params.set('q', query)
  if (cursor) params.set('cursor', cursor)
  if (tag) params.set('tag', tag)
  return requestJson<Page<T>>(`/api/${kind}?${params}`)
}
