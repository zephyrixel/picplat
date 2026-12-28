import { errorCode, type ErrorCode } from '../lib/apiError'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { listPage } from '../api'
import type { MediaItem, CollectionSummary, Counts, Target, SortMode } from '../types'

type GalleryFilters = { query: string; tag: string; sort: SortMode }

export function useGallery<T extends MediaItem | CollectionSummary = MediaItem>(
  visible: boolean,
  kind: Target = 'media',
) {
  const [query, setQuery] = useState('')
  const [tag, setTag] = useState('')
  const [sort, setSort] = useState<SortMode>('newest')
  const filters = useMemo(() => ({ query, tag, sort }), [query, tag, sort])

  const [items, setItems] = useState<T[]>([])
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [error, setError] = useState<ErrorCode>()
  const generation = useRef(0)
  const latest = useRef<GalleryFilters | null>(null)
  const refreshing = useRef(false)
  const load = useCallback(
    async (filters: GalleryFilters) => {
      const currentGeneration = ++generation.current
      latest.current = filters
      refreshing.current = true
      setLoading(true)
      setLoadingMore(false)
      setNextCursor(null)
      try {
        const page = await listPage<T>(kind, filters)
        if (currentGeneration !== generation.current) return
        setItems(page.items)
        setNextCursor(page.next_cursor ?? null)
        setError(undefined)
      } catch (e) {
        if (currentGeneration !== generation.current) return
        setError(errorCode(e))
        setItems([])
      } finally {
        if (currentGeneration === generation.current) {
          refreshing.current = false
          setLoading(false)
        }
      }
    },
    [kind],
  )
  useEffect(() => {
    if (!visible) {
      // A local edit may unlist a card. Drop the old page before re-entering.
      generation.current++
      latest.current = null
      setItems([])
      setLoading(true)
      setError(undefined)
      return
    }
    if (!filters.query) {
      void load(filters)
      return
    }
    // Avoid spending a request against the public API limit for each keystroke.
    const delay = setTimeout(() => void load(filters), 200)
    return () => clearTimeout(delay)
  }, [visible, filters, load])

  const loadMore = useCallback(async () => {
    if (!nextCursor || loadingMore || latest.current !== filters) return
    const currentGeneration = generation.current
    setLoadingMore(true)
    try {
      const page = await listPage<T>(kind, { ...filters, cursor: nextCursor })
      if (currentGeneration !== generation.current) return
      setItems((current) => {
        const seen = new Set(current.map((item) => item.id))
        return [...current, ...page.items.filter((item) => !seen.has(item.id))]
      })
      setNextCursor(page.next_cursor ?? null)
      setError(undefined)
    } catch (e) {
      if (currentGeneration !== generation.current) return
      setError(errorCode(e))
    } finally {
      if (currentGeneration === generation.current) setLoadingMore(false)
    }
  }, [loadingMore, nextCursor, filters, kind])
  const add = useCallback(
    (item: T) => {
      if (item.visibility !== 'public' || ('moderation_status' in item && item.moderation_status !== 'approved')) return
      // The user may have changed views or filters while this upload ran.
      const filters = latest.current
      if (!filters) return
      if (refreshing.current || filters.query || filters.tag || filters.sort !== 'newest') {
        void load(filters)
        return
      }
      setItems((current) => (current.some((existing) => existing.id === item.id) ? current : [item, ...current]))
    },
    [load],
  )
  return {
    items,
    loading,
    loadingMore,
    hasMore: Boolean(nextCursor),
    error,
    add,
    query,
    tag,
    sort,
    updateCounts: (id: string, counts: Counts) => {
      setItems((current) => current.map((item) => (item.id === id ? { ...item, ...counts } : item)))
    },
    onQuery: setQuery,
    onTag: setTag,
    onSort: setSort,
    onRefresh: () => void load(filters),
    onLoadMore: loadMore,
  }
}
