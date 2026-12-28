import { PlayIcon } from '@phosphor-icons/react/Play'
import { useTranslation } from 'react-i18next'
import { useUpload } from '../hooks/useUpload'
import type { ImageItem } from '../types'
import { UploadDropzone } from './UploadDropzone'
import { UploadQueueItem } from './UploadQueueItem'
type Props = { online: boolean; onUploaded: (item: ImageItem) => void }
export function UploadPanel({ online, onUploaded }: Props) {
  const { t } = useTranslation()
  const upload = useUpload(onUploaded)
  return (
    <section className="upload-card">
      <UploadDropzone onFiles={upload.addFiles} />
      {upload.queue.length > 0 && (
        <div className="queue">
          <div className="queue-head">
            <strong>
              {t('upload.queue')} <span>{upload.queue.length}</span>
            </strong>
            <div>
              <button className="small-btn" disabled={!online} onClick={upload.uploadQueued}>
                <PlayIcon size={15} weight="fill" />
                {t('upload.start')}
              </button>
              <button className="ghost-btn" onClick={upload.clear}>
                {t('upload.clear')}
              </button>
            </div>
          </div>
          {upload.queue.map((item) => (
            <UploadQueueItem
              online={online}
              key={item.id}
              item={item}
              onPublic={(checked) => upload.setPublic(item.id, checked)}
              onRetry={() => upload.uploadOne(item)}
              onCancel={() => upload.cancel(item.id)}
              onRemove={() => upload.remove(item.id)}
            />
          ))}
        </div>
      )}
    </section>
  )
}
