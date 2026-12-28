import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { useTranslation } from 'react-i18next'
import type { MediaItem } from '../types'
import { formatBytes, formatDate, shareLink } from '../utils'
import { copyLink } from './CopyMenu'
import { ActivityCounts } from './Counts'
import { Thumbnail } from './Thumbnail'

export function MediaCard({
  item,
  onOpen,
  onTag,
}: {
  item: MediaItem
  onTag?: (tag: string) => void
  onOpen: () => void
}) {
  const { t } = useTranslation()
  return (
    <article className="tile">
      <Thumbnail className="tile-image" item={item} onOpen={onOpen} />
      <div className="tile-info">
        <div className="tile-name" title={item.display_name}>
          {item.display_name}
        </div>
        <div className="tile-meta">
          {formatBytes(item.size)} · {formatDate(item.created_at)}
        </div>
        <ActivityCounts item={item} />
        {item.tags.length > 0 && (
          <div className="tile-labels">
            {item.tags.map((tag) =>
              onTag ? (
                <button key={tag} onClick={() => onTag(tag)} title={t('gallery.filterTag', { tag })}>
                  #{tag}
                </button>
              ) : (
                <span key={tag}>#{tag}</span>
              ),
            )}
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
