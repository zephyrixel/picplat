import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { MusicNotesIcon } from '@phosphor-icons/react/MusicNotes'
import { PlayIcon } from '@phosphor-icons/react/Play'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { MediaItem } from '../types'
import { formatDuration, previewLink } from '../utils'

export function AudioCover({ src }: { src?: string }) {
  const [failed, setFailed] = useState<string>()
  if (!src || failed === src) return <MusicNotesIcon className="music-icon" size={56} weight="duotone" />
  return <img src={src} alt="" loading="lazy" decoding="async" onError={() => setFailed(src)} />
}

// A receipt can arrive before the thumbnail job finishes. Fall back to the
// original image or a muted first frame, then to the appropriate icon.
function Cover({ item, disabled }: { item: MediaItem; disabled: boolean }) {
  const [failed, setFailed] = useState<string>()
  if (item.kind === 'audio') return <AudioCover src={disabled ? undefined : item.thumbnail_url} />
  const video = item.kind === 'video'
  const original = previewLink(item)
  if (disabled || failed === original) return video ? null : <FileImageIcon size={32} weight="duotone" />
  const src = item.thumbnail_url && failed !== item.thumbnail_url ? item.thumbnail_url : original
  const props = { src, loading: 'lazy', onError: () => setFailed(src) } as const
  if (video && src === original) {
    return <video {...props} muted playsInline preload="metadata" aria-hidden="true" />
  }
  return <img {...props} alt={video ? '' : item.display_name} decoding="async" />
}

type Props = {
  item: MediaItem
  className: string
  disabled?: boolean
  onOpen: () => void
}

export function Thumbnail({ item, className, disabled = false, onOpen }: Props) {
  const { t } = useTranslation()
  const duration = item.duration != null ? formatDuration(item.duration) : ''
  return (
    <button
      className={item.kind === 'image' ? className : className + ' media-cover'}
      disabled={disabled}
      onClick={onOpen}
      aria-label={item.display_name}
      aria-description={[t(`media.${item.kind}`), duration].filter(Boolean).join(' · ')}
    >
      <Cover key={item.thumbnail_url ?? item.url} item={item} disabled={disabled} />
      {item.kind === 'video' && (
        <span className="play-icon">
          <PlayIcon size={20} weight="fill" />
        </span>
      )}
      {duration && <span className="media-duration">{duration}</span>}
    </button>
  )
}
