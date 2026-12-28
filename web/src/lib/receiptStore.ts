import type { CollectionReceipt, UploadReceipt } from '../types'
import { parseReceipt } from './receiptBackup'
import { uploadDatabase } from './uploadDatabase'

export async function putReceipt(receipt: UploadReceipt, queueId?: string) {
  const db = await uploadDatabase()
  if (!queueId) {
    await db.put('receipts', receipt)
    return
  }
  // A successful retry replaces the saved file with its receipt atomically.
  const tx = db.transaction(['receipts', 'failed'], 'readwrite')
  await Promise.all([tx.objectStore('failed').delete(queueId), tx.objectStore('receipts').put(receipt), tx.done])
}

export async function forgetReceipt(id: string) {
  const db = await uploadDatabase()
  await db.delete('receipts', id)
}

// Existing records win. Test and insert within one transaction, including
// duplicates in the file and concurrent imports from another tab.
export async function mergeReceipts(receipts: UploadReceipt[], collections: CollectionReceipt[] = []) {
  const db = await uploadDatabase()
  const tx = db.transaction(['receipts', 'collections'], 'readwrite')
  const uploads = tx.objectStore('receipts')
  const sets = tx.objectStore('collections')
  const [ids, collectionIds] = await Promise.all([uploads.getAllKeys(), sets.getAllKeys()])
  const known = new Set(ids)
  const knownCollections = new Set(collectionIds)
  const inserts = []
  for (const receipt of receipts) {
    if (known.has(receipt.media.id)) continue
    known.add(receipt.media.id)
    inserts.push(uploads.add(receipt))
  }
  for (const receipt of collections) {
    if (knownCollections.has(receipt.id)) continue
    knownCollections.add(receipt.id)
    inserts.push(sets.add(receipt))
  }
  await Promise.all([...inserts, tx.done])
  return inserts.length
}

export async function putCollection(receipt: CollectionReceipt) {
  const db = await uploadDatabase()
  await db.put('collections', receipt)
}

export async function forgetCollection(id: string) {
  const db = await uploadDatabase()
  await db.delete('collections', id)
}

const legacyPrefix = 'picplat-media:'

export async function migrateLocalReceipts() {
  const legacy = new Map<string, UploadReceipt>()
  for (const key of Object.keys(localStorage)) {
    if (!key.startsWith(legacyPrefix)) continue
    try {
      const receipt = parseReceipt(localStorage.getItem(key)!)
      if (key === legacyPrefix + receipt.media.id) legacy.set(key, receipt)
    } catch {
      // Leave unreadable entries intact. One damaged record must not block the rest.
    }
  }
  if (!legacy.size) return
  await mergeReceipts([...legacy.values()])
  for (const key of legacy.keys()) localStorage.removeItem(key)
}

export async function loadReceipts() {
  const db = await uploadDatabase()
  const receipts = await db.getAll('receipts')
  // Pre-media IndexedDB records were all images.
  for (const { media } of receipts) {
    media.kind ??= 'image'
    media.duration ??= null
    media.like_count ??= 0
    media.comment_count ??= 0
  }
  return { receipts, collections: await db.getAll('collections') }
}
