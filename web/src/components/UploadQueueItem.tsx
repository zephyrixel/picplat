import { CheckCircle2, FileImage, Loader2, RefreshCw, X } from 'lucide-react'
import type { UploadItem } from '../types'
import { formatBytes } from '../utils'
export function UploadQueueItem({ item, onRetry, onRemove }: { item: UploadItem; onRetry: () => void; onRemove: () => void }) {
  return <div className="queue-row"><FileImage size={19} className="file-icon"/><div className="file-main"><div className="file-name">{item.file.name}</div><div className="file-meta">{formatBytes(item.file.size)}{item.status === 'uploading' && ` · ${item.progress}%`}{item.status === 'error' && <span className="error-text"> · {item.error}</span>}</div>{(item.status === 'uploading' || item.status === 'done') && <div className="progress"><i style={{ width: `${item.progress}%` }}/></div>}</div>{item.status === 'done' ? <CheckCircle2 className="success" size={19}/> : item.status === 'uploading' ? <Loader2 className="spin" size={19}/> : item.status === 'error' ? <button className="icon-btn" onClick={onRetry} aria-label="重试"><RefreshCw size={17}/></button> : <button className="icon-btn" onClick={onRemove} aria-label="移除"><X size={17}/></button>}</div>
}
