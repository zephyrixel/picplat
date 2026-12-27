import { Play } from 'lucide-react'
import { useUpload } from '../hooks/useUpload'
import type { ImageItem } from '../types'
import { UploadDropzone } from './UploadDropzone'
import { UploadQueueItem } from './UploadQueueItem'
type Props = { onUploaded: (item: ImageItem) => void; notify: (message: string, kind?: 'error'|'ok') => void }
export function UploadPanel({ onUploaded, notify }: Props) {
  const upload = useUpload(onUploaded, notify)
  return <section className="upload-card"><UploadDropzone dragging={upload.dragging} onDrag={upload.setDragging} onFiles={upload.addFiles}/>{upload.queue.length > 0 && <div className="queue"><div className="queue-head"><strong>上传队列 <span>{upload.queue.length}</span></strong><div><button className="small-btn" onClick={upload.uploadQueued}><Play size={14}/>开始上传</button><button className="ghost-btn" onClick={upload.clear}>清空</button></div></div>{upload.queue.map(item => <UploadQueueItem key={item.id} item={item} onRetry={() => upload.uploadOne(item)} onCancel={() => upload.cancel(item.id)} onRemove={() => upload.remove(item.id)}/>)}</div>}</section>
}
