import { ArrowClockwiseIcon } from '@phosphor-icons/react/ArrowClockwise'
import { XIcon } from '@phosphor-icons/react/X'
import { useTranslation } from 'react-i18next'
import { fileKind } from '../lib/mediaFormats'
import type { MediaItem, UploadItem } from '../types'
import { formatBytes, formatDuration } from '../utils'
import { QueuePreview } from './QueuePreview'
import { ShareLinks } from './ShareLinks'

export function UploadQueueItem({
  canRetry,
  item,
  result,
  onRetry,
  onCancel,
  onRemove,
}: {
  canRetry: boolean
  item: UploadItem
  result?: MediaItem
  onRetry: () => void
  onCancel: () => void
  onRemove: () => void
}) {
  const { t } = useTranslation()
  const failed = item.status === 'error' || item.status === 'cancelled'
  const meta = result ?? item
  return (
    <div className="queue-row">
      <QueuePreview file={item.file} kind={result?.kind ?? fileKind(item.file) ?? 'image'} done={!!result} />
      <div className="file-main">
        <div className="file-name">{result?.display_name ?? item.file.name}</div>
        <div className="file-meta">
          {formatBytes(result?.size ?? item.file.size)}
          {result?.duration != null && <> · {formatDuration(result.duration)}</>}
          {item.status !== 'queued' && (
            <>
              {' '}
              · {t(`media.${meta.visibility}`)} {meta.tags.map((tag) => ' #' + tag)}
            </>
          )}
          {item.status === 'waiting' && <> · {t('upload.waiting')}</>}
          {item.status === 'uploading' && ` · ${item.progress}%`}
          {failed && (
            <span className="error-text">
              {' · '}
              {item.status === 'cancelled'
                ? t('upload.cancelled')
                : item.errorCode
                  ? t(`errors.${item.errorCode}`)
                  : t('upload.restored')}
            </span>
          )}
          {result && result.moderation_status !== 'approved' && <> · {t(`media.${result.moderation_status}`)}</>}
        </div>
        {result && <ShareLinks item={result} />}
        {item.status === 'uploading' && (
          <div
            className="progress"
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={item.progress}
            aria-valuetext={`${item.progress}%`}
          >
            <i style={{ width: `${item.progress}%` }} />
          </div>
        )}
      </div>
      {item.status === 'uploading' && (
        <button className="icon-btn" onClick={onCancel} aria-label={t('upload.cancel')}>
          <XIcon size={17} />
        </button>
      )}
      {failed && (
        <button className="icon-btn" disabled={!canRetry} onClick={onRetry} aria-label={t('upload.retry')}>
          <ArrowClockwiseIcon size={17} />
        </button>
      )}
      {(item.status === 'queued' || failed) && (
        <button className="icon-btn" onClick={onRemove} aria-label={t('upload.remove')}>
          <XIcon size={17} />
        </button>
      )}
    </div>
  )
}
