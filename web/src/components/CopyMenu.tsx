import { BracketsSquareIcon } from '@phosphor-icons/react/BracketsSquare'
import { CodeIcon } from '@phosphor-icons/react/Code'
import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { LinkSimpleIcon } from '@phosphor-icons/react/LinkSimple'
import { MarkdownLogoIcon } from '@phosphor-icons/react/MarkdownLogo'
import type { ParseKeys } from 'i18next'
import { useTranslation } from 'react-i18next'
import type { ImageItem } from '../types'
import { shareLink } from '../utils'
import { notify } from './Toast'

export async function copyLink(text: string, label: ParseKeys = 'share.direct') {
  try {
    await navigator.clipboard.writeText(text)
    notify.success('share.copied', { label })
  } catch {
    notify.error('share.failed')
  }
}

export function CopyMenu({ item }: { item: ImageItem }) {
  const { t } = useTranslation()
  const url = shareLink(item)
  const alt = item.display_name.replace(/[\\[\]]/g, '\\$&')
  const html = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;')
  const formats = [
    { label: 'share.direct', icon: LinkSimpleIcon, text: url },
    { label: 'share.variant', icon: FileImageIcon, text: shareLink(item, true) },
    { label: 'share.markdown', icon: MarkdownLogoIcon, text: `![${alt}](${url})` },
    { label: 'share.html', icon: CodeIcon, text: `<img src="${html(url)}" alt="${html(item.display_name)}" />` },
    { label: 'share.bbcode', icon: BracketsSquareIcon, text: `[img]${url}[/img]` },
  ] as const
  return (
    <div className="share-grid">
      {formats.map(({ label, icon: Icon, text }) => (
        <button key={label} className="share-btn" onClick={() => copyLink(text, label)}>
          <Icon size={18} />
          <span>{t(label)}</span>
        </button>
      ))}
    </div>
  )
}
