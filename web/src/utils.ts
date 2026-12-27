import type { ImageItem } from './types'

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
export const imageLink = (url: string, key: string) => url || `${location.origin}/i/${key}`

export function shareLink(item: ImageItem, variant = false) {
  const url = imageLink(variant ? (item.variant_url ?? '') : item.url, item.key)
  // Preserve the exact signed path and query when copying a link off-site.
  return url.startsWith('/') ? `${location.origin}${url}` : url
}
