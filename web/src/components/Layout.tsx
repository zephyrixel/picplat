import { CloudArrowUpIcon } from '@phosphor-icons/react/CloudArrowUp'
import { FolderOpenIcon } from '@phosphor-icons/react/FolderOpen'
import { ImagesSquareIcon } from '@phosphor-icons/react/ImagesSquare'
import { StackIcon } from '@phosphor-icons/react/Stack'
import { follow, type View } from '../hooks/useView'
import { LeafIcon } from '@phosphor-icons/react/Leaf'
import { MoonStarsIcon } from '@phosphor-icons/react/MoonStars'
import { PlantIcon } from '@phosphor-icons/react/Plant'
import { SunIcon } from '@phosphor-icons/react/Sun'
import { TranslateIcon } from '@phosphor-icons/react/Translate'
import { WifiSlashIcon } from '@phosphor-icons/react/WifiSlash'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { changeLanguage } from '../i18n'
import { Landscape } from './Landscape'

function LanguagePicker() {
  const { t, i18n } = useTranslation()
  return (
    <label className="language-picker">
      <TranslateIcon size={18} />
      <select
        value={i18n.language}
        onChange={(event) => changeLanguage(event.target.value)}
        aria-label={t('app.language')}
      >
        <option value="zh" lang="zh-CN">
          {t('app.chinese')}
        </option>
        <option value="en" lang="en">
          {t('app.english')}
        </option>
      </select>
    </label>
  )
}

function Navigation({ view }: { view: View }) {
  const { t } = useTranslation()
  return (
    <nav aria-label={t('app.nav')}>
      {(
        [
          ['upload', CloudArrowUpIcon, t('app.upload')],
          ['gallery', ImagesSquareIcon, t('gallery.title')],
          ['collections', StackIcon, t('collections.title')],
          ['uploads', FolderOpenIcon, t('local.title')],
        ] as const
      ).map(([key, Icon, label]) => (
        <a key={key} href={'/#' + key} onClick={follow} aria-current={key === view ? 'page' : undefined}>
          <Icon size={18} weight={key === view ? 'fill' : 'regular'} />
          {label}
        </a>
      ))}
    </nav>
  )
}

export function Layout({
  view,
  children,
  dark,
  onToggleTheme,
  inert,
}: {
  view: View
  children: ReactNode
  dark: boolean
  onToggleTheme: () => void
  inert: boolean
}) {
  const { t } = useTranslation()
  return (
    <div inert={inert} className="app-shell flex min-h-dvh flex-col">
      <header className="topbar frame">
        <a className="brand" href="/#upload" onClick={follow}>
          <div className="brand-mark grid place-items-center">
            <PlantIcon size={24} weight="fill" />
          </div>
          <span className="font-serif">{t('app.brand')}</span>
        </a>
        <Navigation view={view} />
        <div className="top-actions">
          <LanguagePicker />
          <button className="icon-btn" aria-label={t('app.theme')} aria-pressed={dark} onClick={onToggleTheme}>
            {dark ? <SunIcon size={21} weight="duotone" /> : <MoonStarsIcon size={21} weight="duotone" />}
          </button>
        </div>
      </header>
      <main className="frame grow">{children}</main>
      <footer className="frame">
        <span className="flex items-center gap-2">
          <PlantIcon size={18} weight="fill" />
          {t('app.footer')}
        </span>
      </footer>
    </div>
  )
}

export function OfflineNotice() {
  const { t } = useTranslation()
  return (
    <div className="notice" role="status">
      <WifiSlashIcon size={22} />
      <div>
        <strong>{t('app.offline')}</strong>
        <p>{t('app.offlineHint')}</p>
      </div>
    </div>
  )
}

export function Hero() {
  const { t } = useTranslation()
  return (
    <section className="hero">
      <div>
        <p className="eyebrow">
          <LeafIcon size={17} weight="fill" />
          {t('app.eyebrow')}
        </p>
        <h1>
          {t('app.headline')}
          <br />
          <span className="text-clay">{t('app.accent')}</span>
        </h1>
        <p className="subtitle text-muted">{t('app.subtitle')}</p>
      </div>
      <Landscape />
    </section>
  )
}
