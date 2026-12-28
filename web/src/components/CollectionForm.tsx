import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { createCollection } from '../community'
import type { Receipts } from '../hooks/useReceipts'
import { navigate } from '../hooks/useView'
import { errorCode, type ErrorCode } from '../lib/apiError'
import { parseTags, validTags } from '../lib/metadata'
import type { Collection, CollectionEdit, MediaItem } from '../types'
import { MediaFields, type Draft } from './MediaFields'

type Props = {
  collection?: Collection
  initialItem?: MediaItem
  onSave: (edit: CollectionEdit) => Promise<void>
  onCancel: () => void
}

export function CollectionForm({ collection, initialItem, onSave, onCancel }: Props) {
  const { t } = useTranslation()
  const [title, setTitle] = useState(collection?.title ?? '')
  const [description, setDescription] = useState(collection?.description ?? '')
  const [draft, setDraft] = useState<Draft>({
    visibility: collection?.visibility ?? 'unlisted',
    tags: collection?.tags.join(', ') ?? '',
  })
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<ErrorCode>()
  const tags = parseTags(draft.tags)
  const valid =
    !!title.trim() &&
    Array.from(title.trim()).length <= 120 &&
    Array.from(description.trim()).length <= 2000 &&
    validTags(tags)
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !valid) return
    const exposes =
      draft.visibility === 'public' &&
      (initialItem?.visibility === 'unlisted' ||
        (collection?.visibility === 'unlisted' && collection.items.some((item) => item.visibility === 'unlisted')))
    if (exposes && !confirm(t('collections.exposure'))) return
    setBusy(true)
    try {
      await onSave({ title, description, tags, visibility: draft.visibility, confirm_unlisted: exposes })
    } catch (error) {
      setError(errorCode(error))
      setBusy(false)
    }
  }
  return (
    <form className="collection-form" onSubmit={submit}>
      {initialItem && <strong>{t('collections.firstItem', { name: initialItem.display_name })}</strong>}
      <label>
        {t('collections.name')}
        <input className="field" value={title} autoFocus required onChange={(e) => setTitle(e.target.value)} />
      </label>
      <label>
        {t('collections.description')}
        <textarea className="field" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} />
      </label>
      <MediaFields draft={draft} onChange={setDraft} collection />
      <p>{t('collections.access')}</p>
      {error && (
        <p className="error-text" role="alert">
          {t(`errors.${error}`)}
        </p>
      )}
      <div className="form-actions">
        <button className="ghost-btn" type="button" disabled={busy} onClick={onCancel}>
          {t('app.cancel')}
        </button>
        <button className="small-btn" disabled={!valid || busy}>
          {t(collection ? 'local.save' : 'collections.create')}
        </button>
      </div>
    </form>
  )
}

export function NewCollection({
  receipts,
  item,
  onCancel,
}: {
  receipts: Receipts
  item?: MediaItem
  onCancel: () => void
}) {
  const save = async (edit: CollectionEdit) => {
    const items = item
      ? [
          {
            media_id: item.id,
            management_token:
              item.visibility === 'unlisted' ? receipts.records.get(item.id)?.management_token : undefined,
          },
        ]
      : []
    const { collection, management_token } = await createCollection({ ...edit, items })
    const { id, title } = collection
    await receipts.saveCollection({ id, title, management_token })
    navigate(collection.url)
  }
  return <CollectionForm initialItem={item} onCancel={onCancel} onSave={save} />
}
