import { useCallback, useEffect, useRef, useState } from 'react'
import { uploadFile } from '../api'
import { clearFailedUploads, loadFailedUploads, removeFailedUpload, saveFailedUpload } from '../lib/uploadQueuePersistence'
import type { ImageItem, UploadItem } from '../types'
import { createId } from '../utils'

export function useUpload(onUploaded: (item: ImageItem) => void, notify: (message: string, kind?: 'error'|'ok') => void) {
  const [queue, setQueue] = useState<UploadItem[]>([])
  const [dragging, setDragging] = useState(false)
  const active = useRef(new Set<string>())
  const controllers = useRef(new Map<string, AbortController>())

  useEffect(() => {
    let disposed = false
    void loadFailedUploads().then(restored => {
      if (disposed || !restored.length) return
      setQueue(current => {
        const ids = new Set(current.map(item => item.id))
        return [...restored.filter(item => !ids.has(item.id)), ...current]
      })
    })
    return () => {
      disposed = true
      controllers.current.forEach(controller => controller.abort())
      controllers.current.clear()
    }
  }, [])

  const addFiles = useCallback((files: File[]) => {
    const accepted = files.filter(file => file.type.startsWith('image/'))
    if (accepted.length < files.length) notify('已跳过非图片文件', 'error')
    if (accepted.length) setQueue(current => [...current, ...accepted.map(file => ({ id: createId(), file, progress: 0, status: 'queued' as const }))])
  }, [notify])

  useEffect(() => {
    const onPaste = (event: ClipboardEvent) => {
      const files = Array.from(event.clipboardData?.items ?? [])
        .map(item => item.kind === 'file' ? item.getAsFile() : null)
        .filter((file): file is File => !!file && file.type.startsWith('image/'))
      if (files.length) {
        event.preventDefault()
        addFiles(files)
        notify(`已从剪贴板加入 ${files.length} 张图片`)
      }
    }
    window.addEventListener('paste', onPaste)
    return () => window.removeEventListener('paste', onPaste)
  }, [addFiles, notify])

  const uploadOne = useCallback(async (entry: UploadItem) => {
    if (active.current.has(entry.id)) return
    active.current.add(entry.id)
    const controller = new AbortController()
    controllers.current.set(entry.id, controller)
    await removeFailedUpload(entry.id)
    setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: 'uploading', progress: 1, error: undefined } : item))
    try {
      const result = await uploadFile(entry.file, progress => setQueue(current => current.map(item => item.id === entry.id ? { ...item, progress } : item)), controller.signal)
      setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: 'done', progress: 100, result } : item))
      onUploaded(result)
      notify(`${entry.file.name} 上传成功`)
    } catch (error) {
      const cancelled = controller.signal.aborted || (error instanceof DOMException && error.name === 'AbortError')
      const message = cancelled ? '已取消' : (error as Error).message
      const failedEntry: UploadItem = { ...entry, status: cancelled ? 'cancelled' : 'error', error: message }
      setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: failedEntry.status, error: message } : item))
      if (!cancelled) {
        void saveFailedUpload(failedEntry)
        notify(`${entry.file.name} 上传失败`, 'error')
      }
    } finally {
      controllers.current.delete(entry.id)
      active.current.delete(entry.id)
    }
  }, [notify, onUploaded])

  const uploadQueued = useCallback(() => {
    const pending = queue.filter(item => item.status === 'queued' || item.status === 'error' || item.status === 'cancelled')
    let next = 0
    const worker = async () => {
      while (next < pending.length) {
        const item = pending[next++]
        await uploadOne(item)
      }
    }
    void Promise.all(Array.from({ length: Math.min(3, pending.length) }, worker))
  }, [queue, uploadOne])

  const cancel = useCallback((id: string) => {
    controllers.current.get(id)?.abort()
  }, [])

  const remove = useCallback((id: string) => {
    controllers.current.get(id)?.abort()
    setQueue(current => current.filter(item => item.id !== id))
    void removeFailedUpload(id)
  }, [])

  const clear = useCallback(() => {
    controllers.current.forEach(controller => controller.abort())
    setQueue([])
    void clearFailedUploads()
  }, [])

  return { queue, dragging, setDragging, addFiles, uploadOne, uploadQueued, cancel, remove, clear }
}
