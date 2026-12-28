import { InfoIcon } from '@phosphor-icons/react/Info'
import { KeyIcon } from '@phosphor-icons/react/Key'
import { PlayIcon } from '@phosphor-icons/react/Play'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useUpload } from '../hooks/useUpload'
import { parseTags, validTags } from '../lib/metadata'
import type { UploadReceipt } from '../types'
import { MediaFields, type Draft } from './MediaFields'
import { notify } from './Toast'
import { UploadDropzone } from './UploadDropzone'
import { UploadQueueItem } from './UploadQueueItem'

type Props = {
  active: boolean
  online: boolean
  receipts: Map<string, UploadReceipt>
  onUploaded: (receipt: UploadReceipt, queueId: string) => Promise<void>
}
const defaults: Draft = { visibility: 'unlisted', tags: '' }

export function UploadPanel({ active, online, receipts, onUploaded }: Props) {
  const { t } = useTranslation()
  const upload = useUpload({
    onUploaded: async (receipt, { id, file }) => {
      await onUploaded(receipt, id)
      notify.success('upload.success', { name: file.name })
    },
    onFailed: (file) => notify.error('upload.failed', { name: file.name }),
  })
  const [draft, setDraft] = useState(defaults)
  if (!active) return null

  const tags = parseTags(draft.tags)
  const start = () => {
    upload.start({ visibility: draft.visibility, tags })
    setDraft(defaults)
  }
  const count = upload.pending.length
  const queue = upload.queue.filter((item) => !item.mediaId || receipts.has(item.mediaId))
  return (
    <section aria-label={t('app.upload')}>
      <div className="upload-card">
        <UploadDropzone onFiles={upload.addFiles} />
        {(count > 0 || !queue.length) && (
          <div className="upload-settings">
            <MediaFields draft={draft} onChange={setDraft} />
            {count > 0 && (
              <button className="small-btn" disabled={!online || upload.busy || !validTags(tags)} onClick={start}>
                <PlayIcon size={15} weight="fill" />
                {t('upload.start')}
              </button>
            )}
          </div>
        )}
        <div className="upload-notes">
          <p>
            <InfoIcon size={18} weight="duotone" />
            {t('upload.access')}
          </p>
          <p>
            <KeyIcon size={18} weight="duotone" />
            {t('upload.token')}
          </p>
        </div>
        {queue.length > 0 && (
          <div className="queue">
            <div className="queue-head">
              <strong>
                {t('upload.queue')} <span>{queue.length}</span>
              </strong>
              {count > 1 && <span>{t('upload.batch', { count })}</span>}
              {queue.some((item) => item.mediaId) && <a href="#uploads">{t('local.title')} →</a>}
              <button
                className="ghost-btn"
                disabled={upload.busy}
                onClick={() => {
                  upload.clear()
                  setDraft(defaults)
                }}
              >
                {t('upload.clear')}
              </button>
            </div>
            {queue.map((item) => (
              <UploadQueueItem
                key={item.id}
                item={item}
                result={item.mediaId ? receipts.get(item.mediaId)?.media : undefined}
                canRetry={online && !upload.busy}
                onRetry={() => upload.retry(item)}
                onCancel={() => upload.cancel(item.id)}
                onRemove={() => {
                  upload.remove(item.id)
                  if (count === 1 && item.status === 'queued') setDraft(defaults)
                }}
              />
            ))}
          </div>
        )}
      </div>
    </section>
  )
}
