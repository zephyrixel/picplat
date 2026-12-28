import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { getCollection, updateCollection } from '../community'
import type { Receipts } from '../hooks/useReceipts'
import { NewCollection } from './CollectionForm'
import { ApiError, errorCode, type ErrorCode } from '../lib/apiError'
import type { Collection, CollectionReceipt, MediaItem } from '../types'
import { notify } from './Toast'

export const itemLimit = 100

export function appendItem(
  collection: Collection,
  receipt: CollectionReceipt,
  item: MediaItem,
  receipts: Receipts,
  confirmExposure: () => boolean,
) {
  if (collection.items.some((entry) => entry.id === item.id)) throw new ApiError('duplicate')
  if (collection.items.length >= itemLimit) throw new ApiError('full')
  const unlisted = item.visibility === 'unlisted'
  const token = unlisted ? receipts.records.get(item.id)?.management_token : undefined
  if (unlisted && !token) throw new ApiError('ownership')
  const exposes = unlisted && collection.visibility === 'public'
  if (exposes && !confirmExposure()) return
  return updateCollection(receipt, {
    items: [
      ...collection.items.map((entry) => ({ media_id: entry.id })),
      { media_id: item.id, management_token: token },
    ],
    confirm_unlisted: exposes,
  })
}

export function AddToCollection({ item, receipts }: { item: MediaItem; receipts: Receipts }) {
  const { t } = useTranslation()
  const [id, setId] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<ErrorCode>()
  if (item.visibility === 'unlisted' && !receipts.records.has(item.id)) return null
  if (id === 'new') return <NewCollection receipts={receipts} item={item} onCancel={() => setId('')} />
  if (!receipts.collections.size) {
    return (
      <button className="ghost-btn" onClick={() => setId('new')}>
        {t('collections.new')}
      </button>
    )
  }
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    const receipt = receipts.collections.get(id)
    if (busy || !receipt) return
    setError(undefined)
    setBusy(true)
    try {
      const collection = await getCollection(receipt.id)
      const result = await appendItem(collection, receipt, item, receipts, () => confirm(t('collections.exposure')))
      if (result) {
        notify.success('collections.added')
        setId('')
      }
    } catch (e) {
      setError(errorCode(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <form className="curate" onSubmit={submit}>
      <select className="field" aria-label={t('collections.choose')} value={id} onChange={(e) => setId(e.target.value)}>
        <option value="">{t('collections.choose')}</option>
        <option value="new">{t('collections.new')}</option>
        {[...receipts.collections.values()].map((entry) => (
          <option value={entry.id} key={entry.id}>
            {entry.title}
          </option>
        ))}
      </select>
      <button className="secondary-btn" disabled={!id || busy}>
        {t('collections.add')}
      </button>
      {error && (
        <p className="error-text" role="alert">
          {t(`errors.${error}`)}
        </p>
      )}
    </form>
  )
}
