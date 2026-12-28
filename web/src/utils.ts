import type { MediaItem } from './types'

export const formatBytes = (bytes: number) => {
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte']
  const index = !bytes ? 0 : Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1)
  return (bytes / 1024 ** index).toLocaleString(document.documentElement.lang, {
    style: 'unit',
    unit: units[index],
    minimumFractionDigits: index ? 1 : 0,
    maximumFractionDigits: 1,
  })
}
export const formatDate = (value: string | number) =>
  new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: 'medium', timeStyle: 'short' }).format(
    new Date(value),
  )
export const createId = () => crypto.randomUUID?.() ?? `${Date.now()}-${Math.random()}`
const mediaLink = (url: string | undefined, id: string) => url || `${location.origin}/i/${id}`

export function formatDuration(seconds: number) {
  const total = Math.round(seconds)
  const hours = Math.floor(total / 3600)
  const minutes = Math.floor(total / 60) % 60
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${hours ? hours + ':' + pad(minutes) : minutes}:${pad(total % 60)}`
}

export function previewLink(item: MediaItem) {
  if (item.preview_url) return item.preview_url
  const url = mediaLink(item.url, item.id)
  if (item.kind === 'image' || url.startsWith('/')) return url
  // The app CSP allows audio and video from this origin only, even with a CDN.
  return `/i/${item.id}${new URL(url, location.origin).search}`
}

export function shareLink(item: MediaItem, path = item.url) {
  const url = mediaLink(path, item.id)
  // Preserve the exact signed path and query when copying a link off-site.
  return url.startsWith('/') ? `${location.origin}${url}` : url
}
