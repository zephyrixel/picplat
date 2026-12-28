import { errorCode, type ErrorCode } from '../lib/apiError'
import { useCallback, useRef, useState } from 'react'
import { listImages } from '../api'
import type { ImageItem, SortMode } from '../types'
export type GalleryFilters = { query: string; sort: SortMode }
export function useGallery() {
  const [items, setItems] = useState<ImageItem[]>([])
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [error, setError] = useState<ErrorCode>()
  const generation = useRef(0)
  const load = useCallback(async (filters: GalleryFilters) => {
    const currentGeneration = ++generation.current
    setLoading(true)
    setLoadingMore(false)
    setNextCursor(null)
    try {
      const page = await listImages(filters)
      if (currentGeneration !== generation.current) return
      setItems(page.items)
      setNextCursor(page.next_cursor ?? null)
      setError(undefined)
    } catch (e) {
      if (currentGeneration !== generation.current) return
      setError(errorCode(e))
      setItems([])
    } finally {
      if (currentGeneration === generation.current) setLoading(false)
    }
  }, [])
  const loadMore = useCallback(
    async (filters: GalleryFilters) => {
      if (!nextCursor || loadingMore) return
      const currentGeneration = generation.current
      setLoadingMore(true)
      try {
        const page = await listImages({ ...filters, cursor: nextCursor })
        if (currentGeneration !== generation.current) return
        setItems((current) => [...current, ...page.items])
        setNextCursor(page.next_cursor ?? null)
        setError(undefined)
      } catch (e) {
        if (currentGeneration !== generation.current) return
        setError(errorCode(e))
      } finally {
        setLoadingMore(false)
      }
    },
    [loadingMore, nextCursor],
  )
  const add = useCallback((item: ImageItem) => {
    if (item.visibility !== 'public' || item.moderation_status !== 'approved') return
    setItems((current) => (current.some((existing) => existing.id === item.id) ? current : [item, ...current]))
  }, [])
  return { items, loading, loadingMore, nextCursor, error, load, loadMore, add }
}
