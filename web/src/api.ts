import { ApiError } from './lib/apiError'
import type { GalleryPage, UploadReceipt, Visibility, SortMode } from './types'

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, { ...init, cache: 'no-store' }).catch((error) => {
    if (init?.signal?.aborted) throw error
    throw new ApiError('network')
  })
  if (!response.ok) throw ApiError.fromStatus(response.status)
  return response.json().catch(() => {
    throw new ApiError('invalidResponse')
  })
}

export function uploadFile(
  file: File,
  visibility: Visibility,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<UploadReceipt> {
  if (file.size >= 8 * 1024 * 1024) return uploadMultipartFile(file, visibility, onProgress, signal)
  return new Promise((resolve, reject) => {
    const body = new FormData()
    body.append('file', file)
    body.append('display_name', file.name)
    body.append('visibility', visibility)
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
    if (signal) {
      if (signal.aborted) {
        reject(new DOMException('', 'AbortError'))
        return
      }
      signal.addEventListener('abort', abort, { once: true })
    }
    xhr.send(body)
  })
}

type MultipartPart = { part_number: number; etag: string; size?: number }
type MultipartSession = { upload_id: string; chunk_size: number; parts?: MultipartPart[] }
const MULTIPART_SESSION_PREFIX = 'picplat-multipart:'

function multipartSessionKey(file: File): string {
  return `${MULTIPART_SESSION_PREFIX}${file.name}:${file.size}:${file.lastModified}:${file.type}`
}

async function uploadMultipartFile(
  file: File,
  visibility: Visibility,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<UploadReceipt> {
  const key = multipartSessionKey(file) + ':' + visibility
  let session: MultipartSession | undefined
  try {
    session = JSON.parse(localStorage.getItem(key) || 'null') as MultipartSession | undefined
  } catch {
    session = undefined
  }
  if (session) {
    try {
      const status = await api<MultipartSession>(`/api/upload/multipart/${encodeURIComponent(session.upload_id)}`, {
        signal,
      })
      session = { ...session, ...status, parts: status.parts ?? session.parts ?? [] }
    } catch (error) {
      // Only a missing upload invalidates the local session. Keep progress across network failures.
      if (!(error instanceof ApiError && error.code === 'missing')) throw error
      session = undefined
      localStorage.removeItem(key)
    }
  }
  if (!session) {
    session = await api<MultipartSession>('/api/upload/multipart', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        display_name: file.name,
        visibility,
        size: file.size,
      }),
      signal,
    })
    localStorage.setItem(key, JSON.stringify(session))
  }
  const chunkSize = session.chunk_size || 8 * 1024 * 1024
  const parts = new Map<number, MultipartPart>((session.parts || []).map((part) => [part.part_number, part]))
  const count = Math.ceil(file.size / chunkSize)
  onProgress(Math.round((parts.size / count) * 100))
  try {
    for (let index = 0; index < count; index += 1) {
      if (signal?.aborted) throw new DOMException('', 'AbortError')
      const partNumber = index + 1
      if (parts.has(partNumber)) continue
      const chunk = file.slice(index * chunkSize, Math.min(file.size, (index + 1) * chunkSize))
      const result = await api<MultipartPart>(
        `/api/upload/multipart/${encodeURIComponent(session.upload_id)}/parts/${partNumber}`,
        {
          method: 'POST',
          headers: { 'content-type': 'application/octet-stream' },
          body: chunk,
          signal,
        },
      )
      parts.set(partNumber, result)
      localStorage.setItem(key, JSON.stringify({ ...session, parts: Array.from(parts.values()) }))
      onProgress(Math.round((parts.size / count) * 100))
    }
    const result = await api<UploadReceipt>(`/api/upload/multipart/${encodeURIComponent(session.upload_id)}/complete`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ parts: Array.from(parts.values()).sort((a, b) => a.part_number - b.part_number) }),
      signal,
    })
    localStorage.removeItem(key)
    onProgress(100)
    return result
  } catch (error) {
    if (signal?.aborted || (error instanceof DOMException && error.name === 'AbortError')) {
      void fetch(`/api/upload/multipart/${encodeURIComponent(session.upload_id)}`, {
        method: 'DELETE',
      })
      localStorage.removeItem(key)
    }
    throw error
  }
}

export function listImages({
  query = '',
  sort = 'newest' as SortMode,
  cursor,
  limit = 40,
  tag,
}: {
  query?: string
  sort?: SortMode
  cursor?: string
  limit?: number
  tag?: string
} = {}): Promise<GalleryPage> {
  const params = new URLSearchParams({ sort, limit: String(limit) })
  if (query) params.set('q', query)
  if (cursor) params.set('cursor', cursor)
  if (tag) params.set('tag', tag)
  return api<GalleryPage>(`/api/media?${params}`)
}
