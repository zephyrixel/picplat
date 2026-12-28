import { ArrowDownIcon } from '@phosphor-icons/react/ArrowDown'
import { ArrowUpIcon } from '@phosphor-icons/react/ArrowUp'
import { useEffect, useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { getMedia } from '../api'
import { deleteCollection, getCollection, updateCollection } from '../community'
import type { Receipts } from '../hooks/useReceipts'
import { follow, navigate } from '../hooks/useView'
import { ApiError, errorCode, type ErrorCode } from '../lib/apiError'
import type { Collection, Counts, MediaItem } from '../types'
import { appendItem, itemLimit } from './AddToCollection'
import { CollectionForm } from './CollectionForm'
import { copyLink } from './CopyMenu'
import { Discussion } from './Discussion'
import { MediaCard } from './MediaCard'

type Props = {
  id: string
  receipts: Receipts
  onOpen: (item: MediaItem, onCounts: (counts: Counts) => void) => void
}

export function CollectionPage({ id, receipts, onOpen }: Props) {
  const { t } = useTranslation()
  const [collection, setCollection] = useState<Collection>()
  const [editing, setEditing] = useState(false)
  const [busy, setBusy] = useState(false)
  const [link, setLink] = useState('')
  const [error, setError] = useState<ErrorCode>()
  const receipt = receipts.collections.get(id)
  useEffect(() => {
    let active = true
    getCollection(id)
      .then((result) => {
        if (active) setCollection(result)
      })
      .catch((e) => {
        if (active) setError(errorCode(e))
      })
    return () => {
      active = false
    }
  }, [id])

  const failure = error && (
    <p role="alert" className="error-text">
      {t(`errors.${error}`)}
    </p>
  )
  if (!collection) return <div className="library empty">{failure || t('collections.loading')}</div>
  const { items } = collection

  const change = async (action: () => Promise<Collection | undefined>) => {
    if (busy) return
    setBusy(true)
    setError(undefined)
    try {
      const next = await action()
      if (next) setCollection(next)
    } catch (e) {
      setError(errorCode(e))
    } finally {
      setBusy(false)
    }
  }
  const add = (event: FormEvent) => {
    event.preventDefault()
    if (!receipt) return
    void change(async () => {
      const mediaId = link.trim().match(/(?:^|\/i\/)([\w-]+)(?:\?.*)?$/)?.[1]
      if (!mediaId) throw new ApiError('badRequest')
      const item = await getMedia(mediaId)
      const next = await appendItem(collection, receipt, item, receipts, () => confirm(t('collections.exposure')))
      if (next) setLink('')
      return next
    })
  }

  const reorder = (index: number, move?: number) => {
    if (!receipt) return
    const order = items.map((item) => ({ media_id: item.id }))
    const [item] = order.splice(index, 1)
    if (move !== undefined) order.splice(index + move, 0, item)
    void change(() => updateCollection(receipt, { items: order }))
  }

  const remove = () => {
    if (!receipt || !confirm(t('collections.confirmDelete'))) return
    void change(async () => {
      await deleteCollection(receipt)
      await receipts.removeCollection(id)
      navigate('/#collections')
      return undefined
    })
  }

  return (
    <section className="library collection-page">
      <a className="collection-back" href="/#collections" onClick={follow}>
        ← {t('collections.title')}
      </a>
      <div className="section-head">
        <div>
          <div className="section-title">
            <h1>{collection.title}</h1>
          </div>
          <p>
            {t(`media.${collection.visibility}`)} · {t('gallery.count', { count: items.length })}
          </p>
        </div>
        <div className="collection-actions">
          <button
            className="secondary-btn"
            onClick={() => copyLink(location.origin + collection.url, 'collections.link')}
          >
            {t('collections.copy')}
          </button>
          {receipt && !editing && (
            <>
              <button className="small-btn" disabled={busy} onClick={() => setEditing(true)}>
                {t('collections.edit')}
              </button>
              <button className="ghost-btn" disabled={busy} onClick={remove}>
                {t('collections.delete')}
              </button>
            </>
          )}
        </div>
      </div>
      {editing && receipt ? (
        <CollectionForm
          collection={collection}
          onCancel={() => setEditing(false)}
          onSave={async (edit) => {
            const next = await updateCollection(receipt, edit)
            await receipts.saveCollection({ ...receipt, title: next.title })
            setCollection(next)
            setEditing(false)
          }}
        />
      ) : (
        <>
          {collection.description && <p className="collection-description">{collection.description}</p>}
          <div className="tile-labels">
            {collection.tags.map((tag) => (
              <span key={tag}>#{tag}</span>
            ))}
          </div>
        </>
      )}
      {receipt && !editing && (
        <form className="curate" onSubmit={add}>
          <input
            className="field"
            aria-label={t('collections.media')}
            placeholder={t('collections.media')}
            value={link}
            onChange={(e) => setLink(e.target.value)}
          />
          <select
            className="field"
            aria-label={t('collections.uploads')}
            value={receipts.records.has(link) ? link : ''}
            onChange={(e) => setLink(e.target.value)}
          >
            <option value="">{t('collections.uploads')}</option>
            {[...receipts.records.values()].map(
              ({ media }) =>
                media.moderation_status === 'approved' &&
                !items.some((item) => item.id === media.id) && (
                  <option key={media.id} value={media.id}>
                    {media.display_name}
                  </option>
                ),
            )}
          </select>
          <button className="small-btn" disabled={busy || !link.trim() || items.length >= itemLimit}>
            {t('collections.add')}
          </button>
          <p>{t('collections.limit', { count: items.length })}</p>
        </form>
      )}
      {failure}
      {!items.length && <div className="empty">{t('collections.empty')}</div>}
      <div className="collection-grid">
        {items.map((item, index) => (
          <div key={item.id} className="collection-item">
            <MediaCard
              item={item}
              onOpen={() =>
                onOpen(item, (counts) => {
                  setCollection(
                    (current) =>
                      current && {
                        ...current,
                        items: current.items.map((entry) => (entry.id === item.id ? { ...entry, ...counts } : entry)),
                      },
                  )
                })
              }
            />
            {receipt && !editing && (
              <div className="item-actions">
                <span>{index + 1}</span>
                <button
                  className="icon-btn"
                  aria-label={t('collections.up')}
                  disabled={busy || !index}
                  onClick={() => reorder(index, -1)}
                >
                  <ArrowUpIcon size={16} />
                </button>
                <button
                  className="icon-btn"
                  aria-label={t('collections.down')}
                  disabled={busy || index === items.length - 1}
                  onClick={() => reorder(index, 1)}
                >
                  <ArrowDownIcon size={16} />
                </button>
                <button className="ghost-btn" disabled={busy} onClick={() => reorder(index)}>
                  {t('collections.remove')}
                </button>
              </div>
            )}
          </div>
        ))}
      </div>
      <Discussion target="collections" item={collection} />
    </section>
  )
}
