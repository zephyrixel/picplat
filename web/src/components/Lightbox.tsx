import { DownloadSimpleIcon } from '@phosphor-icons/react/DownloadSimple'
import { WarningCircleIcon } from '@phosphor-icons/react/WarningCircle'
import { XIcon } from '@phosphor-icons/react/X'
import { useTranslation } from 'react-i18next'
import { useEffect, useRef, useState } from 'react'
import { AddToCollection } from './AddToCollection'
import { Discussion } from './Discussion'
import type { Receipts } from '../hooks/useReceipts'
import type { Counts, MediaItem } from '../types'
import { formatBytes, formatDate, formatDuration, previewLink } from '../utils'
import { ReportForm } from './ReportForm'
import { copyLink, CopyMenu } from './CopyMenu'
import { AudioCover } from './Thumbnail'

function stopOnUnmount(player: HTMLMediaElement | null) {
  if (!player) return
  return () => {
    player.pause()
    player.removeAttribute('src')
    player.load()
  }
}

function MediaPreview({ item }: { item: MediaItem }) {
  const { t } = useTranslation()
  const [failed, setFailed] = useState(false)
  const source = { src: previewLink(item), onError: () => setFailed(true) }
  const error = failed && (
    <p role="status" className="preview-message">
      <WarningCircleIcon size={32} weight="duotone" />
      {t(item.kind === 'image' ? 'media.noPreview' : 'media.cannotPlay')}
    </p>
  )
  if (error && item.kind !== 'audio') return error
  if (item.kind === 'image') return <img {...source} alt={item.display_name} decoding="async" />
  const player = { ...source, ref: stopOnUnmount, controls: true, preload: 'metadata', 'aria-label': item.display_name }
  if (item.kind === 'video') {
    return (
      <video
        {...player}
        playsInline
        poster={item.thumbnail_url}
        onLoadedMetadata={({ currentTarget }) => {
          // Some browsers can decode only the audio track of a video.
          if (!currentTarget.videoWidth) setFailed(true)
        }}
      />
    )
  }
  return (
    <div className="audio-preview">
      <AudioCover src={item.thumbnail_url} />
      {error || <audio {...player} />}
    </div>
  )
}

export function Lightbox({
  item,
  canReport,
  receipts,
  onCounts,
  onClose,
}: {
  item: MediaItem
  canReport: boolean
  receipts: Receipts
  onCounts: (counts: Counts) => void
  onClose: () => void
}) {
  const { t } = useTranslation()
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
              {formatBytes(item.size)} · {item.duration != null && <>{formatDuration(item.duration)} · </>}
              {formatDate(item.created_at)}
            </small>
            {item.expires_at && <small>{t('share.expires', { date: formatDate(item.expires_at * 1000) })}</small>}
          </div>
          <button ref={closeRef} className="icon-btn" onClick={onClose} aria-label={t('app.close')}>
            <XIcon size={19} />
          </button>
        </div>
        <div className="preview-stage">
          <MediaPreview key={item.id} item={item} />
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
          <button className="ghost-btn" onClick={() => copyLink(location.origin + '/#media/' + item.id, 'social.link')}>
            {t('social.copy')}
          </button>
          {canReport && <ReportForm id={item.id} onSent={onClose} />}
        </div>
        <AddToCollection item={item} receipts={receipts} />
        <Discussion item={item} target="media" onCounts={onCounts} />
      </div>
    </div>
  )
}
