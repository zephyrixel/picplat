import { Clipboard, Copy, FileImage } from 'lucide-react'
import type { ImageItem } from '../types'
import { imageLink } from '../utils'
export function CopyMenu({ item, onCopy }: { item: ImageItem; onCopy: (text: string, label: string) => void }) {
  const url = imageLink(item.url, item.key)
  const variantUrl = imageLink(item.variant_url ?? '', item.key)
  return <div className="share-grid"><ShareButton label="直链" icon={<Copy size={15}/>} onClick={() => onCopy(url, '直链')}/><ShareButton label="WebP 变体" icon={<FileImage size={15}/>} onClick={() => onCopy(variantUrl, 'WebP 变体')}/><ShareButton label="Markdown" icon={<Clipboard size={15}/>} onClick={() => onCopy(`![${item.key}](${url})`, 'Markdown')}/><ShareButton label="HTML" icon={<FileImage size={15}/>} onClick={() => onCopy(`<img src="${url}" alt="${item.key}" />`, 'HTML')}/><ShareButton label="BBCode" icon={<Clipboard size={15}/>} onClick={() => onCopy(`[img]${url}[/img]`, 'BBCode')}/></div>
}
function ShareButton({ label, icon, onClick }: { label: string; icon: React.ReactNode; onClick: () => void }) { return <button className="share-btn" onClick={onClick}>{icon}<span>{label}</span><Copy size={12} className="share-copy"/></button> }
