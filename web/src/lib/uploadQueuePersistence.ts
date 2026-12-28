import type { UploadItem } from '../types'

const DATABASE_NAME = 'picplat-upload-queue'
const DATABASE_VERSION = 1
const STORE_NAME = 'failed'

type StoredUpload = {
  id: string
  name: string
  type: string
  lastModified: number
  file: Blob
  visibility?: UploadItem['visibility']
  errorCode?: UploadItem['errorCode']
}

let database: Promise<IDBDatabase> | undefined
let mutations = Promise.resolve()

function enqueueMutation(operation: () => Promise<void>): Promise<void> {
  const next = mutations.then(operation, operation)
  mutations = next.catch(() => undefined)
  return next
}

function openDatabase(): Promise<IDBDatabase> {
  if (database) return database
  database = new Promise((resolve, reject) => {
    if (!('indexedDB' in window)) {
      reject(new Error('IndexedDB unavailable'))
      return
    }
    const request = window.indexedDB.open(DATABASE_NAME, DATABASE_VERSION)
    request.onupgradeneeded = () => {
      if (!request.result.objectStoreNames.contains(STORE_NAME))
        request.result.createObjectStore(STORE_NAME, { keyPath: 'id' })
    }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error ?? new Error('IndexedDB open failed'))
  })
  database.catch(() => {
    database = undefined
  })
  return database
}

function transactionRequest<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error ?? new Error('IndexedDB request failed'))
  })
}

export async function loadFailedUploads(): Promise<UploadItem[]> {
  try {
    const db = await openDatabase()
    const values = await transactionRequest<StoredUpload[]>(
      db.transaction(STORE_NAME, 'readonly').objectStore(STORE_NAME).getAll(),
    )
    return values.map((value) => ({
      id: value.id,
      file: new File([value.file], value.name, { type: value.type, lastModified: value.lastModified }),
      progress: 0,
      visibility: value.visibility ?? 'unlisted',
      status: 'error' as const,
      errorCode: value.errorCode,
    }))
  } catch {
    return []
  }
}

export function saveFailedUpload(item: UploadItem): Promise<void> {
  return enqueueMutation(async () => {
    try {
      const db = await openDatabase()
      const value: StoredUpload = {
        id: item.id,
        name: item.file.name,
        type: item.file.type,
        lastModified: item.file.lastModified,
        file: item.file,
        visibility: item.visibility,
        errorCode: item.errorCode,
      }
      await transactionRequest(db.transaction(STORE_NAME, 'readwrite').objectStore(STORE_NAME).put(value))
    } catch {
      // Queue persistence is best effort when browser storage is unavailable or full.
    }
  })
}

export function removeFailedUpload(id: string): Promise<void> {
  return enqueueMutation(async () => {
    try {
      const db = await openDatabase()
      await transactionRequest(db.transaction(STORE_NAME, 'readwrite').objectStore(STORE_NAME).delete(id))
    } catch {
      // Queue persistence is best effort when browser storage is unavailable or full.
    }
  })
}

export function clearFailedUploads(): Promise<void> {
  return enqueueMutation(async () => {
    try {
      const db = await openDatabase()
      await transactionRequest(db.transaction(STORE_NAME, 'readwrite').objectStore(STORE_NAME).clear())
    } catch {
      // Queue persistence is best effort when browser storage is unavailable or full.
    }
  })
}
