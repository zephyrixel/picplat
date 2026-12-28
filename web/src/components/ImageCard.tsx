import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
export function ImageCard({
  item,
  selected,
  onSelect,
  onOpen,
  onCopy,
}: {
  item: ImageItem
  selected: boolean
  onSelect: (checked: boolean) => void
  onOpen: () => void
  onCopy: () => void
}) {
  const { t } = useTranslation()
  const originalUrl = item.preview_url ?? imageLink(item.url, item.key)
  const thumbnailUrl = item.thumbnail_url ?? originalUrl
  return (
    <article className={`tile ${selected ? 'selected' : ''}`}>
      <label className="tile-check">
        <input
          type="checkbox"
          checked={selected}
          onChange={(event) => onSelect(event.target.checked)}
          aria-label={t('gallery.select', { name: item.key })}
        />
      </label>
      <button className="tile-image" onClick={onOpen}>
        <img
          src={thumbnailUrl}
          alt={item.key}
          loading="lazy"
          decoding="async"
          onError={(event) => {
            const image = event.currentTarget
            if (image.getAttribute('src') !== originalUrl) image.src = originalUrl
          }}
        />
      </button>
      <div className="tile-info">
        <div className="tile-name" title={item.key}>
          {item.filename ?? item.key.split('/').pop()}
        </div>
        <div className="tile-meta">
          {formatBytes(item.size)} · {formatDate(item.uploaded_at)}
        </div>
        {(item.album || item.folder || !!item.tags?.length) && (
          <div className="tile-labels">
            {item.album && <span>{item.album}</span>}
            {item.folder && <span>{item.folder}</span>}
            {item.tags?.map((tag) => (
              <span key={tag}>#{tag}</span>
            ))}
          </div>
        )}
        <button className="copy-mini" onClick={onCopy}>
          <LinkSimpleIcon size={17} />
          {t('share.copy')}
        </button>
      </div>
    </article>
  )
}
