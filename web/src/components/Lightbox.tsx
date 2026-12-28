import { DownloadSimpleIcon } from '@phosphor-icons/react/DownloadSimple'
import { XIcon } from '@phosphor-icons/react/X'
import { useTranslation } from 'react-i18next'
import { useEffect, useRef } from 'react'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
import { ReportForm } from './ReportForm'
import { CopyMenu } from './CopyMenu'

export function Lightbox({ item, canReport, onClose }: { item: ImageItem; canReport: boolean; onClose: () => void }) {
  const { t } = useTranslation()
  const url = item.preview_url ?? imageLink(item.url, item.id)
  const closeRef = useRef<HTMLButtonElement>(null)

  useEffect(() => {
    const previous = document.activeElement
    closeRef.current?.focus({ preventScroll: true })
    return () => {
      if (previous instanceof HTMLElement) previous.focus({ preventScroll: true })
    }
  }, [])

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
        aria-label={item.display_name}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <div>
            <strong>{item.display_name}</strong>
            <small>
              {formatBytes(item.size)} · {formatDate(item.created_at)}
            </small>
            {item.expires_at && <small>{t('share.expires', { date: formatDate(item.expires_at * 1000) })}</small>}
          </div>
          <button ref={closeRef} className="icon-btn" onClick={onClose} aria-label={t('app.close')}>
            <XIcon size={19} />
          </button>
        </div>
        <div className="preview-stage">
          <img src={url} alt={item.display_name} decoding="async" />
        </div>
        <CopyMenu item={item} />
        <div className="modal-actions">
          <a
            className="secondary-btn"
            href={item.download_url}
            download
            target="_blank"
            rel={item.preview_url ? 'noopener' : 'noreferrer'}
          >
            <DownloadSimpleIcon size={16} />
            {t('share.download')}
          </a>
          {canReport && <ReportForm id={item.id} onSent={onClose} />}
        </div>
      </div>
    </div>
  )
}
