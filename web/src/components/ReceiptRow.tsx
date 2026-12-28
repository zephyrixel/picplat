import { ArrowClockwiseIcon } from '@phosphor-icons/react/ArrowClockwise'
import { GlobeHemisphereWestIcon } from '@phosphor-icons/react/GlobeHemisphereWest'
import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { PencilSimpleIcon } from '@phosphor-icons/react/PencilSimple'
import { TrashIcon } from '@phosphor-icons/react/Trash'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '../api'
import { errorCode } from '../lib/apiError'
import type { MediaItem, UploadReceipt } from '../types'
import { formatBytes, formatDate } from '../utils'
import type { ReceiptAction } from './ReceiptDialog'
import { ShareLinks } from './ShareLinks'
import { Thumbnail } from './Thumbnail'
import { notify } from './Toast'

export function ReceiptRow({
  receipt,
  online,
  onSelect,
  onOpen,
  onSave,
}: {
  receipt: UploadReceipt
  online: boolean
  onSelect: (selection: ReceiptAction) => void
  onOpen: (media: MediaItem) => void
  onSave: (receipt: UploadReceipt) => Promise<void>
}) {
  const { t } = useTranslation()
  const { media } = receipt
  const [busy, setBusy] = useState(false)
  const approved = media.moderation_status === 'approved'
  const expired = !!media.expires_at && media.expires_at * 1000 <= Date.now()
  const refresh = async () => {
    setBusy(true)
    try {
      const updated = await api<MediaItem>('/api/media/' + encodeURIComponent(media.id))
      await onSave({ ...receipt, media: updated })
      notify.success('local.refreshed')
    } catch (e) {
      notify.error(`errors.${errorCode(e)}`)
    } finally {
      setBusy(false)
    }
  }
  return (
    <article className="receipt">
      <Thumbnail
        className="receipt-image"
        item={media}
        disabled={!online || !approved || expired}
        onOpen={() => onOpen(media)}
      />
      <div className="receipt-info">
        <div className="receipt-heading">
          <strong title={media.display_name}>{media.display_name}</strong>
          <span className={'badge ' + media.visibility}>
            {media.visibility === 'public' ? <GlobeHemisphereWestIcon size={14} /> : <LinkSimpleIcon size={14} />}
            {t(`media.${media.visibility}`)}
          </span>
        </div>
        <div className="receipt-meta">
          <time dateTime={media.created_at}>{formatDate(media.created_at)}</time> · {formatBytes(media.size)}
          {media.tags.map((tag) => (
            <span key={tag}>#{tag}</span>
          ))}
        </div>
        {media.moderation_status !== 'approved' && <p className="text-clay">{t(`media.${media.moderation_status}`)}</p>}
        {!!media.expires_at && <p>{t('share.expires', { date: formatDate(media.expires_at * 1000) })}</p>}
        {expired ? <p className="text-clay">{t('local.expired')}</p> : <ShareLinks item={media} />}
      </div>
      <div className="receipt-actions">
        <button
          className="secondary-btn"
          disabled={!online || busy}
          onClick={() => onSelect({ receipt, action: 'edit' })}
        >
          <PencilSimpleIcon size={16} />
          {t('local.edit')}
        </button>
        <button
          className="secondary-btn danger-btn"
          disabled={!online || busy}
          onClick={() => onSelect({ receipt, action: 'delete' })}
        >
          <TrashIcon size={16} />
          {t('local.delete')}
        </button>
        <button
          className="icon-btn"
          title={t('local.refresh')}
          aria-label={t('local.refresh')}
          disabled={!online || busy}
          onClick={refresh}
        >
          <ArrowClockwiseIcon size={18} />
        </button>
        <button className="ghost-btn" disabled={busy} onClick={() => onSelect({ receipt, action: 'forget' })}>
          {t('local.forget')}
        </button>
      </div>
    </article>
  )
}
