import { ArrowClockwiseIcon } from '@phosphor-icons/react/ArrowClockwise'
import { CheckCircleIcon } from '@phosphor-icons/react/CheckCircle'
import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { XIcon } from '@phosphor-icons/react/X'
import { useTranslation } from 'react-i18next'
import type { UploadItem } from '../types'
import { formatBytes } from '../utils'
export function UploadQueueItem({
  online,
  item,
  onRetry,
  onCancel,
  onRemove,
}: {
  online: boolean
  item: UploadItem
  onRetry: () => void
  onCancel: () => void
  onRemove: () => void
}) {
  const { t } = useTranslation()
  const isFailed = item.status === 'error' || item.status === 'cancelled'
  return (
    <div className="queue-row">
      <FileImageIcon size={22} weight="duotone" className="file-icon" />
      <div className="file-main">
        <div className="file-name">{item.file.name}</div>
        <div className="file-meta">
          {formatBytes(item.file.size)}
          {item.status === 'uploading' && ` · ${item.progress}%`}
          {isFailed && (
            <span className="error-text">
              {' '}
              ·{' '}
              {item.status === 'cancelled'
                ? t('upload.cancelled')
                : item.errorCode
                  ? t(`errors.${item.errorCode}`)
                  : t('upload.restored')}
            </span>
          )}
        </div>
        {(item.status === 'uploading' || item.status === 'done') && (
          <div className="progress">
            <i style={{ width: `${item.progress}%` }} />
          </div>
        )}
      </div>
      {item.status === 'done' ? (
        <CheckCircleIcon className="success" size={22} weight="duotone" />
      ) : item.status === 'uploading' ? (
        <button className="icon-btn" onClick={onCancel} aria-label={t('upload.cancel')}>
          <XIcon size={17} />
        </button>
      ) : isFailed ? (
        <button className="icon-btn" disabled={!online} onClick={onRetry} aria-label={t('upload.retry')}>
          <ArrowClockwiseIcon size={17} />
        </button>
      ) : (
        <button className="icon-btn" onClick={onRemove} aria-label={t('upload.remove')}>
          <XIcon size={17} />
        </button>
      )}
    </div>
  )
}
