import { useCallback, useEffect, useRef, useState } from 'react'
import {
  forgetCollection,
  putCollection,
  forgetReceipt,
  loadReceipts,
  mergeReceipts,
  migrateLocalReceipts,
  putReceipt,
} from '../lib/receiptStore'
import { removeFailedUpload } from '../lib/uploadQueuePersistence'
import type { CollectionReceipt, UploadReceipt } from '../types'

export function useReceipts() {
  const [records, setRecords] = useState(new Map<string, UploadReceipt>())
  const [collections, setCollections] = useState(new Map<string, CollectionReceipt>())
  const unsavedCollections = useRef(new Map<string, CollectionReceipt>())
  const [loading, setLoading] = useState(true)
  const [storageError, setStorageError] = useState(false)
  const unsaved = useRef(new Map<string, UploadReceipt>())
  const channel = useRef<BroadcastChannel | null>(null)

  const reload = useCallback(async () => {
    const { receipts: entries, collections } = await loadReceipts()
    const sets = new Map(collections.map((entry) => [entry.id, entry]))
    setCollections(new Map([...sets, ...unsavedCollections.current]))
    const saved = new Map(entries.map((receipt) => [receipt.media.id, receipt]))
    setRecords(new Map([...saved, ...unsaved.current]))
  }, [])

  useEffect(() => {
    // Announce changes without putting tokens or links into cross-tab messages.
    if ('BroadcastChannel' in window) {
      channel.current = new BroadcastChannel('picplat-receipts')
      channel.current.onmessage = () => void reload().catch(() => setStorageError(true))
    }
    migrateLocalReceipts()
      .catch(() => setStorageError(true))
      .then(reload)
      .catch(() => setStorageError(true))
      .finally(() => setLoading(false))
    return () => channel.current?.close()
  }, [reload])

  // An upload has already succeeded at this point. Even on quota errors
  // keep the one-time token available for export until the page closes.
  const save = useCallback(async (receipt: UploadReceipt, queueId?: string) => {
    const id = receipt.media.id
    try {
      await putReceipt(receipt, queueId)
      unsaved.current.delete(id)
      channel.current?.postMessage('changed')
    } catch {
      if (queueId) void removeFailedUpload(queueId)
      unsaved.current.set(id, receipt)
      setStorageError(true)
    }
    setRecords((current) => new Map(current).set(id, receipt))
  }, [])

  const forget = async (id: string) => {
    await forgetReceipt(id)
    unsaved.current.delete(id)
    setRecords((current) => {
      const next = new Map(current)
      next.delete(id)
      return next
    })
    channel.current?.postMessage('changed')
  }

  const saveCollection = async (receipt: CollectionReceipt) => {
    try {
      await putCollection(receipt)
      unsavedCollections.current.delete(receipt.id)
      channel.current?.postMessage('changed')
    } catch {
      unsavedCollections.current.set(receipt.id, receipt)
      setStorageError(true)
    }
    setCollections((current) => new Map(current).set(receipt.id, receipt))
  }

  const removeCollection = async (id: string) => {
    try {
      await forgetCollection(id)
      channel.current?.postMessage('changed')
    } catch {
      setStorageError(true)
    }
    unsavedCollections.current.delete(id)
    setCollections((current) => {
      const next = new Map(current)
      next.delete(id)
      return next
    })
  }

  const restore = async ({
    receipts,
    collections,
  }: {
    receipts: UploadReceipt[]
    collections: CollectionReceipt[]
  }) => {
    const added = await mergeReceipts(receipts, collections)
    await reload()
    if (added) channel.current?.postMessage('changed')
    return added
  }

  return { records, collections, loading, storageError, save, forget, saveCollection, removeCollection, restore }
}

export type Receipts = ReturnType<typeof useReceipts>
