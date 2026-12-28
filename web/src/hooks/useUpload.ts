import { useCallback, useEffect, useRef, useState } from 'react'
import { uploadFile } from '../api'
import { errorCode, isAborted } from '../lib/apiError'
import {
  clearFailedUploads,
  loadFailedUploads,
  removeFailedUpload,
  saveFailedUpload,
} from '../lib/uploadQueuePersistence'
import type { UploadItem, UploadOptions, UploadReceipt } from '../types'
import { createId } from '../utils'

type UploadEvents = {
  onUploaded: (receipt: UploadReceipt, entry: UploadItem) => Promise<void>
  onFailed: (file: File) => void
}

export function useUpload({ onUploaded, onFailed }: UploadEvents) {
  const [queue, setQueue] = useState<UploadItem[]>([])
  const controllers = useRef(new Map<string, AbortController>())

  useEffect(() => {
    let disposed = false
    void loadFailedUploads().then((restored) => {
      if (!disposed && restored.length) setQueue((current) => [...restored, ...current])
    })
    return () => {
      disposed = true
      controllers.current.forEach((controller) => controller.abort())
    }
  }, [])

  const addFiles = useCallback((files: File[]) => {
    setQueue((current) => [
      ...current,
      ...files.map(
        (file): UploadItem => ({
          id: createId(),
          file,
          visibility: 'unlisted',
          tags: [],
          progress: 0,
          status: 'queued',
        }),
      ),
    ])
  }, [])

  const change = (id: string, patch: Partial<UploadItem>) =>
    setQueue((current) => current.map((item) => (item.id === id ? { ...item, ...patch } : item)))

  const uploadOne = async (entry: UploadItem) => {
    const { id, file } = entry
    if (controllers.current.has(id)) return
    const controller = new AbortController()
    controllers.current.set(id, controller)
    change(id, { status: 'uploading', progress: 1, errorCode: undefined })
    try {
      const receipt = await uploadFile(file, entry, (progress) => change(id, { progress }), controller.signal)
      await onUploaded(receipt, entry)
      change(id, { status: 'done', progress: 100, mediaId: receipt.media.id })
    } catch (error) {
      const cancelled = isAborted(error, controller.signal)
      const failed: UploadItem = {
        ...entry,
        status: cancelled ? 'cancelled' : 'error',
        errorCode: cancelled ? undefined : errorCode(error),
      }
      if (cancelled) await removeFailedUpload(id)
      else {
        await saveFailedUpload(failed)
        onFailed(file)
      }
      change(id, failed)
    } finally {
      controllers.current.delete(id)
    }
  }

  const pending = queue.filter((item) => item.status === 'queued')
  const busy = queue.some((item) => item.status === 'waiting' || item.status === 'uploading')
  const start = (options: UploadOptions) => {
    // Freeze just this batch. Files dropped while workers run start unlisted again.
    const batch = pending.map((item) => ({ ...item, ...options }))
    setQueue((current) =>
      current.map((item) => (item.status === 'queued' ? { ...item, ...options, status: 'waiting' } : item)),
    )
    let next = 0
    const worker = async () => {
      while (next < batch.length) {
        const item = batch[next++]
        if (navigator.onLine) await uploadOne(item)
        else change(item.id, { status: 'cancelled' })
      }
    }
    void Promise.all(Array.from({ length: Math.min(3, batch.length) }, worker))
  }

  const remove = (id: string) => {
    setQueue((current) => current.filter((item) => item.id !== id))
    void removeFailedUpload(id)
  }

  const clear = () => {
    setQueue([])
    void clearFailedUploads()
  }

  return {
    queue,
    addFiles,
    pending,
    busy,
    start,
    retry: uploadOne,
    cancel: (id: string) => controllers.current.get(id)?.abort(),
    remove,
    clear,
  }
}
