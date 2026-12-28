import { notify } from '../components/Toast'
import { errorCode } from '../lib/apiError'
import { useCallback, useEffect, useRef, useState } from 'react'
import { uploadFile } from '../api'
import {
  clearFailedUploads,
  loadFailedUploads,
  removeFailedUpload,
  saveFailedUpload,
} from '../lib/uploadQueuePersistence'
import type { ImageItem, UploadItem } from '../types'
import { createId } from '../utils'

export function useUpload(onUploaded: (item: ImageItem) => void) {
  const [queue, setQueue] = useState<UploadItem[]>([])
  const active = useRef(new Set<string>())
  const controllers = useRef(new Map<string, AbortController>())

  useEffect(() => {
    let disposed = false
    void loadFailedUploads().then((restored) => {
      if (disposed || !restored.length) return
      setQueue((current) => {
        const ids = new Set(current.map((item) => item.id))
        return [...restored.filter((item) => !ids.has(item.id)), ...current]
      })
    })
    return () => {
      disposed = true
      controllers.current.forEach((controller) => controller.abort())
      controllers.current.clear()
    }
  }, [])

  const addFiles = useCallback((files: File[]) => {
    setQueue((current) => [
      ...current,
      ...files.map((file) => ({
        id: createId(),
        file,
        visibility: 'unlisted' as const,
        progress: 0,
        status: 'queued' as const,
      })),
    ])
  }, [])

  useEffect(() => {
    const onPaste = (event: ClipboardEvent) => {
      const files = Array.from(event.clipboardData?.items ?? [])
        .map((item) => (item.kind === 'file' ? item.getAsFile() : null))
        .filter((file): file is File => !!file && file.type.startsWith('image/'))
      if (files.length) {
        event.preventDefault()
        addFiles(files)
        notify.success('upload.pasted', { count: files.length })
      }
    }
    window.addEventListener('paste', onPaste)
    return () => window.removeEventListener('paste', onPaste)
  }, [addFiles])

  const uploadOne = useCallback(
    async (entry: UploadItem) => {
      if (active.current.has(entry.id)) return
      active.current.add(entry.id)
      const controller = new AbortController()
      controllers.current.set(entry.id, controller)
      await removeFailedUpload(entry.id)
      setQueue((current) =>
        current.map((item) =>
          item.id === entry.id ? { ...item, status: 'uploading', progress: 1, errorCode: undefined } : item,
        ),
      )
      try {
        const receipt = await uploadFile(
          entry.file,
          entry.visibility,
          (progress) =>
            setQueue((current) => current.map((item) => (item.id === entry.id ? { ...item, progress } : item))),
          controller.signal,
        )
        const result = receipt.media
        try {
          localStorage.setItem(`picplat-media:${result.id}`, JSON.stringify(receipt))
        } catch {
          notify.error('upload.notSaved')
        }
        setQueue((current) =>
          current.map((item) => (item.id === entry.id ? { ...item, status: 'done', progress: 100, result } : item)),
        )
        onUploaded(result)
        notify.success('upload.success', { name: entry.file.name })
      } catch (error) {
        const cancelled = controller.signal.aborted || (error instanceof DOMException && error.name === 'AbortError')
        const failedEntry: UploadItem = {
          ...entry,
          status: cancelled ? 'cancelled' : 'error',
          errorCode: cancelled ? undefined : errorCode(error),
        }
        setQueue((current) =>
          current.map((item) =>
            item.id === entry.id ? { ...item, status: failedEntry.status, errorCode: failedEntry.errorCode } : item,
          ),
        )
        if (!cancelled) {
          void saveFailedUpload(failedEntry)
          notify.error('upload.failed', { name: entry.file.name })
        }
      } finally {
        controllers.current.delete(entry.id)
        active.current.delete(entry.id)
      }
    },
    [onUploaded],
  )

  const uploadQueued = useCallback(() => {
    const pending = queue.filter(
      (item) => item.status === 'queued' || item.status === 'error' || item.status === 'cancelled',
    )
    let next = 0
    const worker = async () => {
      while (next < pending.length && navigator.onLine) {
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
    setQueue((current) => current.filter((item) => item.id !== id))
    void removeFailedUpload(id)
  }, [])

  const clear = useCallback(() => {
    controllers.current.forEach((controller) => controller.abort())
    setQueue([])
    void clearFailedUploads()
  }, [])

  const setPublic = (id: string, checked: boolean) => {
    setQueue((current) =>
      current.map((item) => (item.id === id ? { ...item, visibility: checked ? 'public' : 'unlisted' } : item)),
    )
  }

  return { queue, addFiles, setPublic, uploadOne, uploadQueued, cancel, remove, clear }
}
