import { useCallback, useEffect, useRef, useState } from 'react'
import { uploadFile } from '../api'
import type { ImageItem, UploadItem } from '../types'
import { createId } from '../utils'
export function useUpload(onUploaded: (item: ImageItem) => void, notify: (message: string, kind?: 'error'|'ok') => void) {
  const [queue, setQueue] = useState<UploadItem[]>([])
  const [dragging, setDragging] = useState(false)
  const active = useRef(new Set<string>())
  const addFiles = useCallback((files: File[]) => { const accepted = files.filter(file => file.type.startsWith('image/')); if (accepted.length < files.length) notify('已跳过非图片文件', 'error'); if (accepted.length) setQueue(current => [...current, ...accepted.map(file => ({ id: createId(), file, progress: 0, status: 'queued' as const }))]) }, [notify])
  useEffect(() => { const onPaste = (event: ClipboardEvent) => { const files = Array.from(event.clipboardData?.items ?? []).map(item => item.kind === 'file' ? item.getAsFile() : null).filter((file): file is File => !!file && file.type.startsWith('image/')); if (files.length) { event.preventDefault(); addFiles(files); notify(`已从剪贴板加入 ${files.length} 张图片`) } }; window.addEventListener('paste', onPaste); return () => window.removeEventListener('paste', onPaste) }, [addFiles, notify])
  const uploadOne = useCallback(async (entry: UploadItem) => { if (active.current.has(entry.id)) return; active.current.add(entry.id); setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: 'uploading', progress: 1 } : item)); try { const result = await uploadFile(entry.file, progress => setQueue(current => current.map(item => item.id === entry.id ? { ...item, progress } : item))); setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: 'done', progress: 100, result } : item)); onUploaded(result); notify(`${entry.file.name} 上传成功`) } catch (e) { setQueue(current => current.map(item => item.id === entry.id ? { ...item, status: 'error', error: (e as Error).message } : item)); notify(`${entry.file.name} 上传失败`, 'error') } finally { active.current.delete(entry.id) } }, [notify, onUploaded])
  const uploadQueued = useCallback(() => {
    const pending = queue.filter(item => item.status === 'queued' || item.status === 'error')
    let next = 0
    const worker = async () => {
      while (next < pending.length) {
        const item = pending[next++]
        await uploadOne(item)
      }
    }
    void Promise.all(Array.from({ length: Math.min(3, pending.length) }, worker))
  }, [queue, uploadOne])
  return { queue, dragging, setDragging, addFiles, uploadOne, uploadQueued, remove: (id: string) => setQueue(current => current.filter(item => item.id !== id)), clear: () => setQueue([]) }
}
