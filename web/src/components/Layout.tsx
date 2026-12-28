import { GithubLogoIcon } from '@phosphor-icons/react/GithubLogo'
import { LeafIcon } from '@phosphor-icons/react/Leaf'
import { MoonStarsIcon } from '@phosphor-icons/react/MoonStars'
import { PlantIcon } from '@phosphor-icons/react/Plant'
import { SlidersHorizontalIcon } from '@phosphor-icons/react/SlidersHorizontal'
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

export function Layout({
  children,
  dark,
  onToggleTheme,
  account,
  inert,
}: {
  children: ReactNode
  dark: boolean
  onToggleTheme: () => void
  account?: ReactNode
  inert: boolean
}) {
  const { t } = useTranslation()
  return (
    <div inert={inert} className="app-shell flex min-h-dvh flex-col">
      <header className="topbar frame">
        <div className="brand">
          <div className="brand-mark grid place-items-center">
            <PlantIcon size={24} weight="fill" />
          </div>
          <span className="font-serif">{t('app.brand')}</span>
          <em>{t('app.badge')}</em>
        </div>
        <div className="top-actions">
          <LanguagePicker />
          {account}
          <button className="icon-btn" aria-label={t('app.theme')} aria-pressed={dark} onClick={onToggleTheme}>
            {dark ? <SunIcon size={21} weight="duotone" /> : <MoonStarsIcon size={21} weight="duotone" />}
          </button>
          <a className="icon-btn" href="https://github.com" target="_blank" rel="noreferrer" aria-label={t('app.home')}>
            <GithubLogoIcon size={21} weight="fill" />
          </a>
        </div>
      </header>
      <main className="frame grow">{children}</main>
      <footer className="frame">
        <span className="flex items-center gap-2">
          <PlantIcon size={18} weight="fill" />
          {t('app.footer')}
        </span>
        <span className="flex items-center gap-2">
          <SlidersHorizontalIcon size={16} />
          {t('app.config')}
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
        <p className="eyebrow flex items-center gap-2 text-sage">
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
