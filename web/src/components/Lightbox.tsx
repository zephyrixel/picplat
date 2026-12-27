import type { ParseKeys } from 'i18next'
import { useTranslation } from 'react-i18next'
import { Download, Trash2, X } from 'lucide-react'
import { useEffect } from 'react'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
import { CopyMenu } from './CopyMenu'

export function Lightbox({
  item,
  onClose,
  onCopy,
  onDelete,
}: {
  item: ImageItem
  onClose: () => void
  onCopy: (text: string, label: ParseKeys) => void
  onDelete: () => void
}) {
  const { t } = useTranslation()
  const url = item.preview_url ?? imageLink(item.url, item.key)
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [onClose])

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-label={item.key}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <div>
            <strong>{item.key.split('/').pop()}</strong>
            <small>
              {formatBytes(item.size)} · {formatDate(item.uploaded_at)}
            </small>
            {item.expires_at && <small>{t('share.expires', { date: formatDate(item.expires_at * 1000) })}</small>}
          </div>
          <button className="icon-btn" onClick={onClose} aria-label={t('app.close')}>
            <X size={19} />
          </button>
        </div>
        <div className="preview-stage">
          <img src={url} alt={item.key} decoding="async" />
        </div>
        <CopyMenu item={item} onCopy={onCopy} />
        <div className="modal-actions">
          <a
            className="secondary-btn"
            href={url}
            download
            target="_blank"
            rel={item.preview_url ? 'noopener' : 'noreferrer'}
          >
            <Download size={16} />
            {t('share.download')}
          </a>
          <button className="danger-btn" onClick={onDelete}>
            <Trash2 size={16} />
            {t('share.delete')}
          </button>
        </div>
      </div>
    </div>
  )
}
