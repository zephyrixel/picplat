import { useCallback, useState } from 'react'
import { deleteImages, listImages } from '../api'
import type { ImageItem } from '../types'
export function useGallery(notify: (message: string, kind?: 'error'|'ok') => void) {
  const [items, setItems] = useState<ImageItem[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const load = useCallback(async () => { setLoading(true); try { setItems((await listImages()).items); setError('') } catch (e) { setError((e as Error).message); setItems([]) } finally { setLoading(false) } }, [])
  const add = useCallback((item: ImageItem) => setItems(current => [item, ...current]), [])
  const remove = useCallback(async (keys: string[]) => { try { await deleteImages(keys); setItems(current => current.filter(item => !keys.includes(item.key))); notify(`已删除 ${keys.length} 项`) } catch (e) { notify((e as Error).message, 'error'); throw e } }, [notify])
  return { items, loading, error, load, add, remove }
}
