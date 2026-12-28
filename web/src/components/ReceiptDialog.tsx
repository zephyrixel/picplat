import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { updateMedia } from '../api'
import { errorCode } from '../lib/apiError'
import { parseTags, validName, validTags } from '../lib/metadata'
import type { Receipts } from '../hooks/useReceipts'
import type { MediaChanges, UploadReceipt } from '../types'
import { MediaFields, type Draft } from './MediaFields'
import { notify } from './Toast'

export type ReceiptAction = { receipt: UploadReceipt; action: 'edit' | 'forget' }

export function ReceiptDialog({
  selection,
  receipts,
  onClose,
  online,
}: {
  selection: ReceiptAction
  receipts: Receipts
  onClose: () => void
  online: boolean
}) {
  const { t } = useTranslation()
  const { receipt, action } = selection
  const { media } = receipt
  const editing = action === 'edit'
  const ref = useRef<HTMLDialogElement>(null)
  const [name, setName] = useState(media.display_name)
  const [draft, setDraft] = useState<Draft>({ visibility: media.visibility, tags: media.tags.join(', ') })
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])

  const changes: MediaChanges = {}
  if (name !== media.display_name) changes.display_name = name
  if (draft.visibility !== media.visibility) changes.visibility = draft.visibility
  if (draft.tags !== media.tags.join(', ')) changes.tags = parseTags(draft.tags)
  const canEdit = online && validName(name) && validTags(changes.tags ?? []) && Object.keys(changes).length > 0

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || (editing && !canEdit)) return
    setBusy(true)
    try {
      if (editing) {
        const updated = await updateMedia(receipt, changes)
        await receipts.save({ ...receipt, media: updated })
        notify.success('local.saved')
      } else {
        await receipts.forget(media.id)
        notify.success('local.forgotten')
      }
      onClose()
    } catch (e) {
      setError(editing ? t(`errors.${errorCode(e)}`) : t('local.writeFailed'))
      setBusy(false)
    }
  }

  return (
    <dialog
      ref={ref}
      aria-labelledby="receipt-title"
      className="receipt-dialog modal"
      onCancel={(e) => {
        e.preventDefault()
        if (!busy) onClose()
      }}
    >
      <form onSubmit={submit}>
        <h2 id="receipt-title">{editing ? t('local.edit') : t('local.forget')}</h2>
        {editing ? (
          <>
            <label>
              {t('media.name')}
              <input
                value={name}
                onChange={(e) => setName(e.target.value)}
                aria-invalid={!validName(name)}
                className="field"
                required
              />
            </label>
            {!validName(name) && (
              <p role="alert" className="error-text">
                {t('media.invalidName')}
              </p>
            )}
            <MediaFields draft={draft} onChange={setDraft} />
            <p>{t('media.access')}</p>
          </>
        ) : (
          <>
            <strong>{media.display_name}</strong>
            <p>{t('local.confirmForget')}</p>
          </>
        )}
        {error && (
          <p role="alert" className="error-text">
            {error}
          </p>
        )}
        <div className="form-actions">
          <button type="button" className="ghost-btn" disabled={busy} onClick={onClose}>
            {t('app.cancel')}
          </button>
          <button type="submit" className="small-btn" disabled={busy || (editing && !canEdit)}>
            {editing ? t('local.save') : t('local.forgetOnly')}
          </button>
        </div>
      </form>
    </dialog>
  )
}
