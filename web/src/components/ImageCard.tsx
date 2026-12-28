import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, shareLink } from '../utils'
import { copyLink } from './CopyMenu'
import { Thumbnail } from './Thumbnail'

export function ImageCard({
  item,
  onOpen,
  onTag,
}: {
  item: ImageItem
  onTag: (tag: string) => void
  onOpen: () => void
}) {
  const { t } = useTranslation()
  return (
    <article className="tile">
      <button className="tile-image" onClick={onOpen} aria-label={item.display_name}>
        <Thumbnail item={item} />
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
              <button key={tag} onClick={() => onTag(tag)} title={t('gallery.filterTag', { tag })}>
                #{tag}
              </button>
            ))}
          </div>
        )}
        <button className="copy-mini" onClick={() => copyLink(shareLink(item))}>
          <LinkSimpleIcon size={17} />
          {t('share.copy')}
        </button>
      </div>
    </article>
  )
}
