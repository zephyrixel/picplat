import type { UploadItem, UploadOptions } from '../types'
import { readLocal, writeLocal } from './localStorage'
import { uploadDatabase } from './uploadDatabase'

export async function loadFailedUploads(): Promise<UploadItem[]> {
  try {
    const db = await uploadDatabase()
    const values = await db.getAll('failed')
    return values.map((value) => ({
      id: value.id,
      file: new File([value.file], value.name, { type: value.type, lastModified: value.lastModified }),
      progress: 0,
      visibility: value.visibility ?? 'unlisted',
      tags: value.tags ?? [],
      status: 'error',
      errorCode: value.errorCode,
    }))
  } catch {
    return []
  }
}

// Only retry files are best effort. A lost management token must be surfaced separately.
async function updateQueue(operation: (db: Awaited<ReturnType<typeof uploadDatabase>>) => Promise<unknown>) {
  try {
    await operation(await uploadDatabase())
  } catch {
    // Keep the queue usable if the browser refuses storage.
  }
}

export function saveFailedUpload(item: UploadItem) {
  return updateQueue((db) =>
    db.put('failed', {
      id: item.id,
      name: item.file.name,
      type: item.file.type,
      lastModified: item.file.lastModified,
      file: item.file,
      visibility: item.visibility,
      tags: item.tags,
      errorCode: item.errorCode,
    }),
  )
}

export function removeFailedUpload(id: string) {
  return updateQueue((db) => db.delete('failed', id))
}

export function clearFailedUploads() {
  return updateQueue((db) => db.clear('failed'))
}

// Preserve the existing lookup key and read older entries containing part data.
// The server lists completed parts on resume, so persist only the session ID.
export function multipartProgress(file: File, { visibility, tags }: UploadOptions) {
  const key = `picplat-multipart:${file.name}:${file.size}:${file.lastModified}:${file.type}:${visibility}` +
    (tags.length ? ':' + JSON.stringify(tags) : '')
  let uploadId: string | undefined
  const saved = readLocal(key)
  if (saved) {
    try {
      const id = JSON.parse(saved)?.upload_id
      if (typeof id === 'string') uploadId = id
    } catch {
      writeLocal(key, null)
    }
  }
  return {
    uploadId,
    save: (id: string) => writeLocal(key, JSON.stringify({ upload_id: id })),
    clear: () => writeLocal(key, null),
  }
}
