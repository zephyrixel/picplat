import { CaretDownIcon } from '@phosphor-icons/react/CaretDown'
import { CopyIcon } from '@phosphor-icons/react/Copy'
import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { MediaItem } from '../types'
import { shareLink } from '../utils'
import { CopyMenu, copyLink } from './CopyMenu'

export function ShareLinks({ item }: { item: MediaItem }) {
  const { t } = useTranslation()
  const [expanded, setExpanded] = useState(false)
  const id = useId()
  if (!item.url) return null
  const link = shareLink(item)
  return (
    <div className="share-links">
      <div className="link-line">
        <a href={item.url} target="_blank" rel="noopener" title={link}>
          {link}
        </a>
        <button className="secondary-btn" onClick={() => copyLink(link)}>
          <CopyIcon size={16} />
          {t('share.copy')}
        </button>
        <button
          className="icon-btn"
          aria-label={t('share.formats')}
          title={t('share.formats')}
          onClick={() => setExpanded(!expanded)}
          aria-expanded={expanded}
          aria-controls={id}
        >
          <CaretDownIcon size={16} />
        </button>
      </div>
      <div id={id} hidden={!expanded}>
        {expanded && <CopyMenu item={item} />}
      </div>
    </div>
  )
}
