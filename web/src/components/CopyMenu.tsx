import type { ParseKeys } from 'i18next'
import { Clipboard, Copy, FileImage } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { shareLink } from '../utils'

export function CopyMenu({ item, onCopy }: { item: ImageItem; onCopy: (text: string, label: ParseKeys) => void }) {
  const { t } = useTranslation()
  const url = shareLink(item)
  const formats = [
    { label: 'share.direct', icon: Copy, text: url },
    { label: 'share.variant', icon: FileImage, text: shareLink(item, true) },
    { label: 'share.markdown', icon: Clipboard, text: `![${item.key}](${url})` },
    { label: 'share.html', icon: FileImage, text: `<img src="${url}" alt="${item.key}" />` },
    { label: 'share.bbcode', icon: Clipboard, text: `[img]${url}[/img]` },
  ] as const
  return (
    <div className="share-grid">
      {formats.map(({ label, icon: Icon, text }) => (
        <button key={label} className="share-btn" onClick={() => onCopy(text, label)}>
          <Icon size={15} />
          <span>{t(label)}</span>
          <Copy size={12} className="share-copy" />
        </button>
      ))}
    </div>
  )
}
