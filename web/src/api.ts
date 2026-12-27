import { ApiError } from './lib/apiError'
import type { Album, GalleryPage, ImageItem, LibraryCatalog, SortMode, Tag } from './types'

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const method = (init?.method ?? 'GET').toUpperCase()
  const headers = new Headers(init?.headers)
  if (method !== 'GET' && method !== 'HEAD' && method !== 'OPTIONS') {
    Object.entries(csrfHeaders()).forEach(([key, value]) => headers.set(key, value))
  }
  const response = await fetch(path, { ...init, headers, credentials: 'same-origin', cache: 'no-store' }).catch(
    (error) => {
      if (init?.signal?.aborted) throw error
      throw new ApiError('network')
    },
  )
  if (!response.ok) throw ApiError.fromStatus(response.status, path)
  return response.json().catch(() => {
    throw new ApiError('invalidResponse')
  })
}

export type AuthInfo = {
  authenticated: boolean
  auth_enabled: boolean
  username?: string
  quota_bytes?: number
  quota_files?: number
  used_bytes?: number
  used_files?: number
}
export type TokenInfo = { id: number; name: string; created_at: string }
export const authMe = () => api<AuthInfo>('/api/auth/me')
export const login = (username: string, password: string) =>
  api<AuthInfo>('/api/auth/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username, password }),
  })
export const logout = () => api<AuthInfo>('/api/auth/logout', { method: 'POST' })
export const listTokens = () => api<TokenInfo[]>('/api/auth/tokens')
export const createToken = (name: string) =>
  api<TokenInfo & { token: string; warning: string }>('/api/auth/tokens', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  })
export const revokeToken = (id: number) => api(`/api/auth/tokens/${id}`, { method: 'DELETE' })

export function uploadFile(
  file: File,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<ImageItem> {
  if (file.size >= 8 * 1024 * 1024) return uploadMultipartFile(file, onProgress, signal)
  return new Promise((resolve, reject) => {
    const body = new FormData()
    body.append('file', file)
    const xhr = new XMLHttpRequest()
    xhr.open('POST', '/api/upload')
    xhr.withCredentials = true
    Object.entries(csrfHeaders()).forEach(([key, value]) => xhr.setRequestHeader(key, value))
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(Math.round((event.loaded / event.total) * 100))
    }
    const cleanup = () => signal?.removeEventListener('abort', abort)
    const abort = () => xhr.abort()
    xhr.onload = () => {
      cleanup()
      if (xhr.status < 200 || xhr.status >= 300) return reject(ApiError.fromStatus(xhr.status))
      try {
        resolve(JSON.parse(xhr.responseText) as ImageItem)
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
type MultipartSession = { upload_id: string; key: string; chunk_size: number; parts?: MultipartPart[] }
const MULTIPART_SESSION_PREFIX = 'picplat-multipart:'

function multipartSessionKey(file: File): string {
  return `${MULTIPART_SESSION_PREFIX}${file.name}:${file.size}:${file.lastModified}:${file.type}`
}

function csrfHeaders(): HeadersInit {
  const csrf = document.cookie
    .split('; ')
    .find((value) => value.startsWith('picplat_csrf='))
    ?.split('=')
    .slice(1)
    .join('=')
  return csrf ? { 'x-csrf-token': decodeURIComponent(csrf) } : {}
}

async function uploadMultipartFile(
  file: File,
  onProgress: (progress: number) => void,
  signal?: AbortSignal,
): Promise<ImageItem> {
  const key = multipartSessionKey(file)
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
        filename: file.name,
        content_type: file.type || 'application/octet-stream',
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
    const result = await api<ImageItem>(`/api/upload/multipart/${encodeURIComponent(session.upload_id)}/complete`, {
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
        headers: csrfHeaders(),
        credentials: 'same-origin',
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
  album,
  tag,
  folder,
}: {
  query?: string
  sort?: SortMode
  cursor?: string
  limit?: number
  album?: number
  tag?: string
  folder?: string
} = {}): Promise<GalleryPage> {
  const params = new URLSearchParams({ sort, limit: String(limit) })
  if (query) params.set('q', query)
  if (cursor) params.set('cursor', cursor)
  if (album) params.set('album', String(album))
  if (tag) params.set('tag', tag)
  if (folder) params.set('folder', folder)
  return api<GalleryPage>(`/api/images?${params}`)
}
export const deleteImages = (keys: string[]) =>
  api('/api/images', {
    method: 'DELETE',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ keys }),
  })
export const getLibrary = () => api<LibraryCatalog>('/api/library')
export const createAlbum = (name: string) =>
  api<Album>('/api/albums', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  })
export const deleteAlbum = (id: number) => api(`/api/albums/${id}`, { method: 'DELETE' })
export const createTag = (name: string) =>
  api<Tag>('/api/tags', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  })
export const deleteTag = (id: number) => api(`/api/tags/${id}`, { method: 'DELETE' })
export const organizeImages = (body: {
  keys: string[]
  album_id?: number
  clear_album?: boolean
  folder?: string
  tags?: string[]
  filename?: string
}) =>
  api<{ updated: number }>('/api/images/metadata', {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
