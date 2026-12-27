import { Clipboard, Copy, Download, FileImage, Trash2, X } from 'lucide-react'
import type { ImageItem } from '../types'
import { formatBytes, formatDate, imageLink } from '../utils'

type Props = { item: ImageItem; onClose: () => void; onCopy: (text: string, label: string) => void; onDelete: () => void }
export function ShareModal({ item, onClose, onCopy, onDelete }: Props) {
  const url = imageLink(item.url, item.key)
  return <div className="modal-backdrop" onClick={onClose}><div className="modal" onClick={event => event.stopPropagation()}><div className="modal-head"><div><strong>{item.key.split('/').pop()}</strong><small>{formatBytes(item.size)} · {formatDate(item.uploaded_at)}</small></div><button className="icon-btn" onClick={onClose} aria-label="关闭"><X size={19}/></button></div><div className="preview-stage"><img src={url} alt={item.key}/></div><div className="share-grid"><ShareButton label="直链" icon={<Copy size={15}/>} onClick={() => onCopy(url, '直链')}/><ShareButton label="Markdown" icon={<Clipboard size={15}/>} onClick={() => onCopy(`![${item.key}](${url})`, 'Markdown')}/><ShareButton label="HTML" icon={<FileImage size={15}/>} onClick={() => onCopy(`<img src="${url}" alt="${item.key}" />`, 'HTML')}/><ShareButton label="BBCode" icon={<Clipboard size={15}/>} onClick={() => onCopy(`[img]${url}[/img]`, 'BBCode')}/></div><div className="modal-actions"><a className="secondary-btn" href={url} download target="_blank" rel="noreferrer"><Download size={16}/>下载图片</a><button className="danger-btn" onClick={onDelete}><Trash2 size={16}/>删除</button></div></div></div>
}
function ShareButton({ label, icon, onClick }: { label: string; icon: React.ReactNode; onClick: () => void }) { return <button className="share-btn" onClick={onClick}>{icon}<span>{label}</span><Copy size={12} className="share-copy"/></button> }
