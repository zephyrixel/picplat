import { ArrowClockwiseIcon } from '@phosphor-icons/react/ArrowClockwise'
import { ArrowsDownUpIcon } from '@phosphor-icons/react/ArrowsDownUp'
import { FunnelIcon } from '@phosphor-icons/react/Funnel'
import { ImagesSquareIcon } from '@phosphor-icons/react/ImagesSquare'
import { MagnifyingGlassIcon } from '@phosphor-icons/react/MagnifyingGlass'
import { SpinnerGapIcon } from '@phosphor-icons/react/SpinnerGap'
import { WarningCircleIcon } from '@phosphor-icons/react/WarningCircle'
import { XIcon } from '@phosphor-icons/react/X'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { ErrorCode } from '../lib/apiError'
import { mediaKinds, type MediaKind, type SortMode } from '../types'
import { VirtualGallery, type VirtualGalleryProps } from './VirtualGallery'

type Props = VirtualGalleryProps & {
  standalone: boolean
  loading: boolean
  error?: ErrorCode
  tag: string
  query: string
  sort: SortMode
  onQuery: (value: string) => void
  onSort: (value: SortMode) => void
  onRefresh: () => void
}

export function Gallery(props: Props) {
  const { t } = useTranslation()
  const {
    items: loaded,
    loading,
    loadingMore,
    hasMore,
    error,
    query,
    sort,
    tag,
    onTag,
    onQuery,
    onSort,
    onRefresh,
    onLoadMore,
    onOpen,
  } = props
  const Title = props.standalone ? 'h1' : 'h2'
  const [kind, setKind] = useState<MediaKind | 'all'>('all')
  const items = useMemo(() => (kind === 'all' ? loaded : loaded.filter((item) => item.kind === kind)), [kind, loaded])
  const hasFilter = Boolean(query || tag || kind !== 'all')
  return (
    <section className="library" aria-label={t('gallery.title')}>
      <div className="section-head">
        <div>
          <div className="section-title">
            <Title>{t('gallery.title')}</Title>
            <span>{t('gallery.count', { count: items.length })}</span>
          </div>
          <p>{t('gallery.storage')}</p>
        </div>
        <div className="library-tools">
          <label className="search">
            <MagnifyingGlassIcon size={19} />
            <input
              value={query}
              onChange={(event) => onQuery(event.target.value)}
              placeholder={t('gallery.search')}
              aria-label={t('gallery.search')}
            />
          </label>
          <label className="sort-picker">
            <FunnelIcon size={18} />
            <select
              value={kind}
              onChange={(event) => setKind(event.target.value as typeof kind)}
              aria-label={t('gallery.kind')}
            >
              <option value="all">{t('gallery.all')}</option>
              {mediaKinds.map((value) => (
                <option key={value} value={value}>
                  {t(`media.${value}`)}
                </option>
              ))}
            </select>
          </label>
          <label className="sort-picker">
            <ArrowsDownUpIcon size={18} />
            <select
              value={sort}
              onChange={(event) => onSort(event.target.value as SortMode)}
              aria-label={t('gallery.sort')}
            >
              <option value="newest">{t('gallery.newest')}</option>
              <option value="oldest">{t('gallery.oldest')}</option>
              <option value="largest">{t('gallery.largest')}</option>
              <option value="likes">{t('gallery.likes')}</option>
              <option value="comments">{t('gallery.comments')}</option>
            </select>
          </label>
          <button className="icon-btn bordered" onClick={onRefresh} aria-label={t('gallery.refresh')}>
            <ArrowClockwiseIcon size={20} />
          </button>
        </div>
      </div>
      {tag && (
        <button
          className="tag-filter secondary-btn"
          onClick={() => onTag('')}
          aria-label={t('gallery.clearTag', { tag })}
        >
          <span className="truncate">#{tag}</span>
          <XIcon size={15} />
        </button>
      )}
      {error && (
        <div className="notice" role="alert">
          <WarningCircleIcon size={18} />
          <div>
            <strong>{t('gallery.unavailable')}</strong>
            <p>{t(`errors.${error}`)}</p>
          </div>
          <button className="icon-btn" onClick={onRefresh} aria-label={t('gallery.reload')}>
            <ArrowClockwiseIcon size={19} />
          </button>
        </div>
      )}
      {loading ? (
        <div className="empty">
          <SpinnerGapIcon className="spin" size={30} />
          <p>{t('gallery.loading')}</p>
        </div>
      ) : !items.length && !hasMore && !error ? (
        <div className="empty">
          <div className="empty-icon">
            <ImagesSquareIcon size={34} weight="duotone" />
          </div>
          <h3>{hasFilter ? t('gallery.noResults') : t('gallery.empty')}</h3>
          <p>{hasFilter ? t('gallery.tryAgain') : t('gallery.first')}</p>
        </div>
      ) : (
        (items.length > 0 || (hasMore && !error)) && (
          <VirtualGallery
            key={kind}
            items={items}
            hasMore={hasMore && !error}
            onTag={onTag}
            loadingMore={loadingMore}
            onLoadMore={onLoadMore}
            onOpen={onOpen}
          />
        )
      )}
    </section>
  )
}
