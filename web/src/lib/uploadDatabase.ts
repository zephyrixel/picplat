import { openDB, type DBSchema, type IDBPDatabase } from 'idb'
import type { CollectionReceipt, UploadItem, UploadReceipt } from '../types'

type StoredUpload = {
  id: string
  name: string
  type: string
  lastModified: number
  file: Blob
  visibility?: UploadItem['visibility']
  tags?: string[]
  errorCode?: UploadItem['errorCode']
}

interface UploadDatabase extends DBSchema {
  failed: { key: string; value: StoredUpload }
  collections: { key: string; value: CollectionReceipt }
  receipts: { key: string; value: UploadReceipt }
}

let database: Promise<IDBPDatabase<UploadDatabase>> | undefined

export function uploadDatabase() {
  if (!database) {
    // A v1 tab may hold the upgrade open. Keep uploading and allow export
    // instead of waiting indefinitely for it to close.
    database = new Promise((resolve, reject) => {
      openDB<UploadDatabase>('picplat-upload-queue', 3, {
        upgrade(db, oldVersion) {
          if (oldVersion < 1) db.createObjectStore('failed', { keyPath: 'id' })
          if (oldVersion < 3) db.createObjectStore('collections', { keyPath: 'id' })
          if (oldVersion < 2) db.createObjectStore('receipts', { keyPath: 'media.id' })
        },
        blocked() {
          reject(new Error('Database upgrade blocked'))
        },
        blocking(_, __, event) {
          const connection = event.target as IDBDatabase
          connection.close()
          database = undefined
        },
        terminated() {
          database = undefined
        },
      }).then(
        (db) => {
          database = Promise.resolve(db)
          resolve(db)
        },
        (error) => {
          database = undefined
          reject(error)
        },
      )
    })
  }
  return database
}
