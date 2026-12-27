import { useTranslation } from 'react-i18next'
import { CheckCircle2, FileImage, Loader2, RefreshCw, X } from 'lucide-react'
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
      <FileImage size={19} className="file-icon" />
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
        <CheckCircle2 className="success" size={19} />
      ) : item.status === 'uploading' ? (
        <button className="icon-btn" onClick={onCancel} aria-label={t('upload.cancel')}>
          <X size={17} />
        </button>
      ) : isFailed ? (
        <button className="icon-btn" disabled={!online} onClick={onRetry} aria-label={t('upload.retry')}>
          <RefreshCw size={17} />
        </button>
      ) : (
        <button className="icon-btn" onClick={onRemove} aria-label={t('upload.remove')}>
          <X size={17} />
        </button>
      )}
    </div>
  )
}
