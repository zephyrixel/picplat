import { MagnifyingGlassIcon } from '@phosphor-icons/react/MagnifyingGlass'
import { ArrowsDownUpIcon } from '@phosphor-icons/react/ArrowsDownUp'
import { StackIcon } from '@phosphor-icons/react/Stack'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useGallery } from '../hooks/useGallery'
import type { Receipts } from '../hooks/useReceipts'
import { follow } from '../hooks/useView'
import type { CollectionSummary, SortMode } from '../types'
import { formatDate } from '../utils'
import { ActivityCounts } from './Counts'
import { NewCollection } from './CollectionForm'

export function SavedCollections({ receipts }: { receipts: Receipts }) {
  const { t } = useTranslation()
  if (!receipts.collections.size) return null
  return (
    <section className="saved-collections">
      <h2>{t('collections.mine')}</h2>
      <div>
        {[...receipts.collections.values()].map((entry) => (
          <a className="secondary-btn" key={entry.id} href={'/c/' + entry.id} onClick={follow}>
            <StackIcon size={17} />
            <span className="truncate">{entry.title}</span>
          </a>
        ))}
      </div>
    </section>
  )
}

export function Collections({ receipts, online }: { receipts: Receipts; online: boolean }) {
  const { t } = useTranslation()
  const [creating, setCreating] = useState(false)
  const list = useGallery<CollectionSummary>(online, 'collections')
  return (
    <section className="library collections">
      <div className="section-head">
        <div>
          <div className="section-title">
            <h1>{t('collections.title')}</h1>
          </div>
          <p>{t('collections.intro')}</p>
        </div>
        {!creating && (
          <button className="small-btn" disabled={!online} onClick={() => setCreating(true)}>
            <StackIcon size={18} />
            {t('collections.new')}
          </button>
        )}
      </div>
      {creating && <NewCollection receipts={receipts} onCancel={() => setCreating(false)} />}
      <SavedCollections receipts={receipts} />
      {online && (
        <section aria-label={t('collections.public')}>
          <div className="section-head">
            <h2>{t('collections.public')}</h2>
            <div className="library-tools">
              <label className="search">
                <MagnifyingGlassIcon size={19} />
                <input
                  value={list.query}
                  onChange={(e) => list.onQuery(e.target.value)}
                  placeholder={t('collections.search')}
                  aria-label={t('collections.search')}
                />
              </label>
              <label className="sort-picker">
                <ArrowsDownUpIcon size={18} />
                <select
                  value={list.sort}
                  aria-label={t('gallery.sort')}
                  onChange={(e) => list.onSort(e.target.value as SortMode)}
                >
                  <option value="newest">{t('gallery.newest')}</option>
                  <option value="likes">{t('gallery.likes')}</option>
                  <option value="comments">{t('gallery.comments')}</option>
                </select>
              </label>
            </div>
          </div>
          {list.tag && (
            <button className="secondary-btn tag-filter" onClick={() => list.onTag('')}>
              #{list.tag} ×
            </button>
          )}
          {list.error && (
            <p className="error-text" role="alert">
              {t(`errors.${list.error}`)}
              <button className="ghost-btn" onClick={list.onRefresh}>
                {t('gallery.refresh')}
              </button>
            </p>
          )}
          {list.loading ? (
            <p role="status">{t('collections.loading')}</p>
          ) : (
            <div className="collection-grid">
              {list.items.map((item) => (
                <article key={item.id} className="tile collection-card">
                  <div className="collection-meta">
                    <StackIcon size={17} />
                    {t('gallery.count', { count: item.item_count })} · {formatDate(item.created_at)}
                  </div>
                  <h3>
                    <a href={item.url} onClick={follow}>
                      {item.title}
                    </a>
                  </h3>
                  <p>{item.description}</p>
                  <div className="tile-labels">
                    {item.tags.map((tag) => (
                      <button key={tag} onClick={() => list.onTag(tag)}>
                        #{tag}
                      </button>
                    ))}
                  </div>
                  <ActivityCounts item={item} />
                </article>
              ))}
            </div>
          )}
          {!list.loading && !list.error && !list.items.length && <p className="empty">{t('collections.noResults')}</p>}
          {list.hasMore && (
            <button className="secondary-btn" disabled={list.loadingMore} onClick={list.onLoadMore}>
              {t('gallery.loadMore')}
            </button>
          )}
        </section>
      )}
    </section>
  )
}
