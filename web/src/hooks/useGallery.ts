import { notify } from '../components/Toast'
import { errorCode, type ErrorCode } from '../lib/apiError'
import { useCallback, useRef, useState } from 'react'
import { deleteImages, listImages } from '../api'
import type { ImageItem, SortMode } from '../types'
export type GalleryFilters = { query: string; sort: SortMode; album?: number; tag?: string; folder?: string }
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
  const add = useCallback(
    (item: ImageItem) =>
      setItems((current) => (current.some((existing) => existing.key === item.key) ? current : [item, ...current])),
    [],
  )
  const remove = useCallback(async (keys: string[]) => {
    try {
      await deleteImages(keys)
      setItems((current) => current.filter((item) => !keys.includes(item.key)))
      notify.success('gallery.deleted', { count: keys.length })
    } catch (e) {
      notify.requestError(e)
      throw e
    }
  }, [])
  return { items, loading, loadingMore, nextCursor, error, load, loadMore, add, remove }
}
