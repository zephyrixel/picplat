import { SpinnerGapIcon } from '@phosphor-icons/react/SpinnerGap'
import { useTranslation } from 'react-i18next'
import { useVirtualizer } from '@tanstack/react-virtual'
import { gsap } from 'gsap'
import { useEffect, useRef, useState } from 'react'
import type { MediaItem } from '../types'
import { MediaCard } from './MediaCard'

export type VirtualGalleryProps = {
  items: MediaItem[]
  loadingMore: boolean
  hasMore: boolean
  onTag: (tag: string) => void
  onLoadMore: () => void
  onOpen: (item: MediaItem) => void
}

export function VirtualGallery({ items, hasMore, loadingMore, onLoadMore, onOpen, onTag }: VirtualGalleryProps) {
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

  // If a cursor page added no matches, let the user opt in to searching
  // further instead of fetching the entire catalog for a rare media type.
  const [requestedAt, setRequestedAt] = useState<number>()
  const noNewMatches = requestedAt === items.length
  useEffect(() => {
    const last = virtualRows[virtualRows.length - 1]
    if (!hasMore || loadingMore || noNewMatches) return
    if (!rows || (last && last.index >= rows - 2)) {
      setRequestedAt(items.length)
      onLoadMore()
    }
  }, [virtualRows, rows, items.length, hasMore, loadingMore, noNewMatches, onLoadMore])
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
                    <MediaCard key={item.id} item={item} onTag={onTag} onOpen={() => onOpen(item)} />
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
      {hasMore && !loadingMore && noNewMatches && (
        <div className="virtual-loading">
          <button className="secondary-btn" onClick={onLoadMore}>
            {t('gallery.loadMore')}
          </button>
        </div>
      )}
    </>
  )
}
