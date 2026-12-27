import type { ImageItem } from './types'

export const formatBytes = (bytes: number) => {
  if (!bytes) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB']
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1)
  return `${(bytes / 1024 ** index).toFixed(index ? 1 : 0)} ${units[index]}`
}
export const formatDate = (value: string) => new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(value))
export const createId = () => crypto.randomUUID?.() ?? `${Date.now()}-${Math.random()}`
export const imageLink = (url: string, key: string) => url || `${location.origin}/i/${key}`

export function shareLink(item: ImageItem, variant = false) {
  const url = imageLink(variant ? item.variant_url ?? '' : item.url, item.key)
  // Preserve the exact signed path and query when copying a link off-site.
  return (item.expires_at || item.preview_url) && url.startsWith('/') ? `${location.origin}${url}` : url
}
