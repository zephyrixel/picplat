import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { useState } from 'react'
import type { ImageItem } from '../types'
import { imageLink } from '../utils'

// A receipt can arrive before the asynchronous thumbnail job finishes.
export function Thumbnail({ item }: { item: ImageItem }) {
  const original = item.preview_url ?? imageLink(item.url, item.id)
  const [failed, setFailed] = useState<string>()
  if (failed === original) return <FileImageIcon size={32} weight="duotone" />
  const src = item.thumbnail_url && failed !== item.thumbnail_url ? item.thumbnail_url : original
  return <img src={src} alt={item.display_name} loading="lazy" decoding="async" onError={() => setFailed(src)} />
}
