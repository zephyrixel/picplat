import { ArrowClockwiseIcon } from '@phosphor-icons/react/ArrowClockwise'
import { ArrowsDownUpIcon } from '@phosphor-icons/react/ArrowsDownUp'
import { ImagesSquareIcon } from '@phosphor-icons/react/ImagesSquare'
import { MagnifyingGlassIcon } from '@phosphor-icons/react/MagnifyingGlass'
import { SpinnerGapIcon } from '@phosphor-icons/react/SpinnerGap'
import { WarningCircleIcon } from '@phosphor-icons/react/WarningCircle'
import { useTranslation } from 'react-i18next'
import type { ErrorCode } from '../lib/apiError'
import { useVirtualizer } from '@tanstack/react-virtual'
import { gsap } from 'gsap'
import { useEffect, useRef, useState } from 'react'
import type { ImageItem, SortMode } from '../types'
import { shareLink } from '../utils'
import { ImageCard } from './ImageCard'

type Props = {
  items: ImageItem[]
  loading: boolean
  loadingMore: boolean
  hasMore: boolean
  error?: ErrorCode
  query: string
  sort: SortMode
  onQuery: (value: string) => void
  onSort: (value: SortMode) => void
  onRefresh: () => void
  onLoadMore: () => void
  onOpen: (item: ImageItem) => void
  onCopyLink: (url: string) => void
}

function VirtualGallery({
  items,
  hasMore,
  loadingMore,
  onLoadMore,
  onOpen,
  onCopyLink,
}: Pick<Props, 'items' | 'hasMore' | 'loadingMore' | 'onLoadMore' | 'onOpen' | 'onCopyLink'>) {
  const { t } = useTranslation()
  const parentRef = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const element = parentRef.current
    if (!element) return
    const observer = new ResizeObserver((entries) => setWidth(entries[0]?.contentRect.width ?? 0))
    observer.observe(element)
    setWidth(element.clientWidth)
    return () => observer.disconnect()
  }, [])
  const minCardWidth = 230
  const gap = 14
  const columns = Math.max(1, Math.floor((width + gap) / (minCardWidth + gap)))
  const rows = Math.ceil(items.length / columns)
  const rowVirtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 315,
    overscan: 4,
  })
  const virtualRows = rowVirtualizer.getVirtualItems()

  // Animate the first row once. Scrolling and measuring virtual rows must stay independent of GSAP.
  const ready = width > 0 && virtualRows.length > 0
  useEffect(() => {
    if (!ready || !parentRef.current) return
    const motion = gsap.matchMedia()
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return
      observer.disconnect()
      motion.add(
        '(prefers-reduced-motion: no-preference)',
        () => {
          gsap.from('.gallery-virtual-row:first-child .tile', {
            y: 8,
            scale: 0.985,
            duration: 0.4,
            stagger: 0.04,
            ease: 'power2.out',
            clearProps: 'transform',
          })
        },
        parentRef,
      )
    })
    observer.observe(parentRef.current)
    return () => {
      observer.disconnect()
      motion.revert()
    }
  }, [ready])

  useEffect(() => {
    const last = virtualRows[virtualRows.length - 1]
    if (last && last.index >= rows - 2 && hasMore && !loadingMore) onLoadMore()
  }, [virtualRows, rows, hasMore, loadingMore, onLoadMore])
  return (
    <>
      <div className="gallery-viewport" ref={parentRef}>
        <div className="gallery-virtual-content" style={{ height: `${rowVirtualizer.getTotalSize()}px` }}>
          {virtualRows.map((row) => (
            <div
              key={row.key}
              ref={(element) => {
                if (element) rowVirtualizer.measureElement(element)
              }}
              data-index={row.index}
              className="gallery-virtual-row"
              style={{
                transform: `translateY(${row.start}px)`,
                gap,
                gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              }}
            >
              {Array.from({ length: columns }, (_, column) => items[row.index * columns + column]).map(
                (item, column) =>
                  item ? (
                    <ImageCard
                      key={item.id}
                      item={item}
                      onOpen={() => onOpen(item)}
                      onCopy={() => onCopyLink(shareLink(item))}
                    />
                  ) : (
                    <div key={`empty-${column}`} />
                  ),
              )}
            </div>
          ))}
        </div>
      </div>
      {loadingMore && (
        <div className="virtual-loading">
          <SpinnerGapIcon className="spin" size={15} />
          {t('gallery.more')}
        </div>
      )}
    </>
  )
}

export function Gallery(props: Props) {
  const { t } = useTranslation()
  const {
    items,
    loading,
    loadingMore,
    hasMore,
    error,
    query,
    sort,
    onQuery,
    onSort,
    onRefresh,
    onLoadMore,
    onOpen,
    onCopyLink,
  } = props
  const hasFilter = Boolean(query)
  return (
    <section className="library">
      <div className="section-head">
        <div>
          <div className="section-title">
            <h2>{t('gallery.title')}</h2>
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
            <ArrowsDownUpIcon size={18} />
            <select
              value={sort}
              onChange={(event) => onSort(event.target.value as SortMode)}
              aria-label={t('gallery.sort')}
            >
              <option value="newest">{t('gallery.newest')}</option>
              <option value="oldest">{t('gallery.oldest')}</option>
              <option value="largest">{t('gallery.largest')}</option>
            </select>
          </label>
          <button className="icon-btn bordered" onClick={onRefresh} aria-label={t('gallery.refresh')}>
            <ArrowClockwiseIcon size={20} />
          </button>
        </div>
      </div>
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
      ) : !items.length && !error ? (
        <div className="empty">
          <div className="empty-icon">
            <ImagesSquareIcon size={34} weight="duotone" />
          </div>
          <h3>{hasFilter ? t('gallery.noResults') : t('gallery.empty')}</h3>
          <p>{hasFilter ? t('gallery.tryAgain') : t('gallery.first')}</p>
        </div>
      ) : (
        items.length > 0 && (
          <VirtualGallery
            items={items}
            hasMore={hasMore}
            loadingMore={loadingMore}
            onLoadMore={onLoadMore}
            onOpen={onOpen}
            onCopyLink={onCopyLink}
          />
        )
      )}
    </section>
  )
}
