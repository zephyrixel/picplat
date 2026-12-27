import { Copy } from 'lucide-react'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
export function ImageCard({ item, selected, onSelect, onOpen, onCopy }: { item: ImageItem; selected: boolean; onSelect: (checked: boolean) => void; onOpen: () => void; onCopy: () => void }) {
  const originalUrl = imageLink(item.url, item.key)
  const thumbnailUrl = imageLink(item.thumbnail_url ?? '', item.key)
  return <article className={`tile ${selected ? 'selected' : ''}`}><div className="tile-check"><input type="checkbox" checked={selected} onChange={event => onSelect(event.target.checked)} aria-label={`选择 ${item.key}`}/></div><button className="tile-image" onClick={onOpen}><img src={thumbnailUrl} alt={item.key} loading="lazy" decoding="async" onError={event => { const image = event.currentTarget; if (image.src !== originalUrl) { image.onerror = null; image.src = originalUrl } }}/></button><div className="tile-info"><div className="tile-name" title={item.key}>{item.key.split('/').pop()}</div><div className="tile-meta">{formatBytes(item.size)} · {formatDate(item.uploaded_at)}</div><button className="copy-mini" onClick={onCopy}><Copy size={14}/>复制直链</button></div></article>
}
