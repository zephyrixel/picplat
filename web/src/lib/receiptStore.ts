import type { UploadReceipt } from '../types'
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
export async function mergeReceipts(receipts: UploadReceipt[]) {
  const db = await uploadDatabase()
  const tx = db.transaction('receipts', 'readwrite')
  const existing = new Set(await tx.store.getAllKeys())
  const additions: UploadReceipt[] = []
  for (const receipt of receipts) {
    if (existing.has(receipt.media.id)) continue
    existing.add(receipt.media.id)
    additions.push(receipt)
  }
  await Promise.all([...additions.map((entry) => tx.store.add(entry)), tx.done])
  return additions.length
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
  }
  return receipts
}
