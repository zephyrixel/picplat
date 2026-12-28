import { readLocal, writeLocal } from '../lib/localStorage'
import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'
import { en } from './en'
import { zh } from './zh'

declare module 'i18next' {
  interface CustomTypeOptions {
    resources: { translation: typeof en }
  }
}

const preference = 'picplat-language'

function initialLanguage() {
  const saved = readLocal(preference)
  if (saved === 'zh' || saved === 'en') return saved
  return navigator.languages.map((tag) => tag.split('-')[0]).find((lang) => lang === 'zh' || lang === 'en') ?? 'zh'
}

i18n.on('languageChanged', (language) => {
  document.documentElement.lang = language === 'zh' ? 'zh-CN' : 'en'
  document.title = i18n.t('app.title')
  document.querySelector('meta[name="description"]')?.setAttribute('content', i18n.t('app.description'))
})

void i18n.use(initReactI18next).init({
  resources: { en: { translation: en }, zh: { translation: zh } },
  lng: initialLanguage(),
  fallbackLng: 'zh',
  interpolation: { escapeValue: false },
})

export function changeLanguage(language: string) {
  writeLocal(preference, language)
  void i18n.changeLanguage(language)
}
