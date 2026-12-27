import { Languages, Moon, MoreHorizontal, Settings2, Sun, WifiOff, Zap } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { changeLanguage } from '../i18n'

function LanguagePicker() {
  const { t, i18n } = useTranslation()
  return (
    <label className="language-picker">
      <Languages size={15} />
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
}: {
  children: ReactNode
  dark: boolean
  onToggleTheme: () => void
  account?: ReactNode
}) {
  const { t } = useTranslation()
  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark">
            <Zap size={18} fill="currentColor" />
          </div>
          <span>{t('app.brand')}</span>
          <em>{t('app.badge')}</em>
        </div>
        <div className="top-actions">
          <LanguagePicker />
          {account}
          <button className="icon-btn" aria-label={t('app.theme')} onClick={onToggleTheme}>
            {dark ? <Sun size={18} /> : <Moon size={18} />}
          </button>
          <a className="icon-btn" href="https://github.com" target="_blank" rel="noreferrer" aria-label={t('app.home')}>
            <MoreHorizontal size={19} />
          </a>
        </div>
      </header>
      <main className="content">{children}</main>
      <footer>
        <span>{t('app.footer')}</span>
        <span>
          <Settings2 size={14} />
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
      <WifiOff size={19} />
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
        <p className="eyebrow">{t('app.eyebrow')}</p>
        <h1>
          {t('app.headline')}
          <br />
          <span>{t('app.accent')}</span>
        </h1>
        <p className="subtitle">{t('app.subtitle')}</p>
      </div>
      <div className="hero-art">
        <div className="orb orb-a" />
        <div className="orb orb-b" />
        <Zap size={52} />
      </div>
    </section>
  )
}
