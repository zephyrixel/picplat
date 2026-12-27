import type { GalleryPage, ImageItem, SortMode } from './types'

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, init)
  const data = await response.json().catch(() => ({ error: `请求失败（${response.status}）` }))
  if (!response.ok) throw new Error(data.error || data.message || `请求失败（${response.status}）`)
  return data as T
}

export function uploadFile(file: File, onProgress: (progress: number) => void): Promise<ImageItem> {
  return new Promise((resolve, reject) => {
    const body = new FormData()
    body.append('file', file)
    const xhr = new XMLHttpRequest()
    xhr.open('POST', '/api/upload')
    xhr.upload.onprogress = event => { if (event.lengthComputable) onProgress(Math.round(event.loaded / event.total * 100)) }
    xhr.onload = () => {
      try {
        const data = JSON.parse(xhr.responseText)
        xhr.status >= 200 && xhr.status < 300 ? resolve(data as ImageItem) : reject(new Error(data.error || '上传失败'))
      } catch { reject(new Error('服务器响应无效')) }
    }
    xhr.onerror = () => reject(new Error('网络连接失败'))
    xhr.send(body)
  })
}

export function listImages({ query = '', sort = 'newest' as SortMode, cursor, limit = 40 }: { query?: string; sort?: SortMode; cursor?: string; limit?: number } = {}): Promise<GalleryPage> {
  const params = new URLSearchParams({ sort, limit: String(limit) })
  if (query) params.set('q', query)
  if (cursor) params.set('cursor', cursor)
  return api<GalleryPage>(`/api/images?${params}`)
}
export const deleteImages = (keys: string[]) => api('/api/images', { method: 'DELETE', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ keys }) })
