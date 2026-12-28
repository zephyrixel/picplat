import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
export function ImageCard({ item, onOpen, onCopy }: { item: ImageItem; onOpen: () => void; onCopy: () => void }) {
  const { t } = useTranslation()
  const originalUrl = item.preview_url ?? imageLink(item.url, item.id)
  const thumbnailUrl = item.thumbnail_url ?? originalUrl
  return (
    <article className="tile">
      <button className="tile-image" onClick={onOpen}>
        <img
          src={thumbnailUrl}
          alt={item.display_name}
          loading="lazy"
          decoding="async"
          onError={(event) => {
            const image = event.currentTarget
            if (image.getAttribute('src') !== originalUrl) image.src = originalUrl
          }}
        />
      </button>
      <div className="tile-info">
        <div className="tile-name" title={item.display_name}>
          {item.display_name}
        </div>
        <div className="tile-meta">
          {formatBytes(item.size)} · {formatDate(item.created_at)}
        </div>
        {item.tags.length > 0 && (
          <div className="tile-labels">
            {item.tags.map((tag) => (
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
