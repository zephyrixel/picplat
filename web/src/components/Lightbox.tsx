import { Download, Trash2, X } from 'lucide-react'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'
import { CopyMenu } from './CopyMenu'
export function Lightbox({ item, onClose, onCopy, onDelete }: { item: ImageItem; onClose: () => void; onCopy: (text: string, label: string) => void; onDelete: () => void }) {
  const url = imageLink(item.url, item.key)
  return <div className="modal-backdrop" onClick={onClose}><div className="modal" onClick={event => event.stopPropagation()}><div className="modal-head"><div><strong>{item.key.split('/').pop()}</strong><small>{formatBytes(item.size)} · {formatDate(item.uploaded_at)}</small></div><button className="icon-btn" onClick={onClose} aria-label="关闭"><X size={19}/></button></div><div className="preview-stage"><img src={url} alt={item.key}/></div><CopyMenu item={item} onCopy={onCopy}/><div className="modal-actions"><a className="secondary-btn" href={url} download target="_blank" rel="noreferrer"><Download size={16}/>下载图片</a><button className="danger-btn" onClick={onDelete}><Trash2 size={16}/>删除</button></div></div></div>
}
