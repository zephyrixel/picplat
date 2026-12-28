import { BracketsSquareIcon } from '@phosphor-icons/react/BracketsSquare'
import { CodeIcon } from '@phosphor-icons/react/Code'
import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { MarkdownLogoIcon } from '@phosphor-icons/react/MarkdownLogo'
import type { ParseKeys } from 'i18next'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { shareLink } from '../utils'

export function CopyMenu({ item, onCopy }: { item: ImageItem; onCopy: (text: string, label: ParseKeys) => void }) {
  const { t } = useTranslation()
  const url = shareLink(item)
  const formats = [
    { label: 'share.direct', icon: LinkSimpleIcon, text: url },
    { label: 'share.variant', icon: FileImageIcon, text: shareLink(item, true) },
    { label: 'share.markdown', icon: MarkdownLogoIcon, text: `![${item.key}](${url})` },
    { label: 'share.html', icon: CodeIcon, text: `<img src="${url}" alt="${item.key}" />` },
    { label: 'share.bbcode', icon: BracketsSquareIcon, text: `[img]${url}[/img]` },
  ] as const
  return (
    <div className="share-grid">
      {formats.map(({ label, icon: Icon, text }) => (
        <button key={label} className="share-btn" onClick={() => onCopy(text, label)}>
          <Icon size={18} />
          <span>{t(label)}</span>
        </button>
      ))}
    </div>
  )
}
