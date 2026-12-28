import { readLocal, writeLocal } from '../lib/localStorage'
import { useEffect, useLayoutEffect, useState } from 'react'

const key = 'picplat-theme'
const scheme = window.matchMedia('(prefers-color-scheme: dark)')

export function useTheme() {
  const [preference, setPreference] = useState(() => {
    const saved = readLocal(key)
    return saved === 'light' || saved === 'dark' ? saved : null
  })
  const [systemDark, setSystemDark] = useState(scheme.matches)
  const dark = preference ? preference === 'dark' : systemDark

  useEffect(() => {
    if (preference) return
    const update = () => setSystemDark(scheme.matches)
    scheme.addEventListener('change', update)
    return () => scheme.removeEventListener('change', update)
  }, [preference])

  useLayoutEffect(() => {
    const root = document.documentElement
    root.dataset.theme = dark ? 'dark' : 'light'
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content', getComputedStyle(root).backgroundColor)
  }, [dark])

  const toggleTheme = () => {
    const next = dark ? 'light' : 'dark'
    writeLocal(key, next)
    setPreference(next)
  }
  return { dark, toggleTheme }
}
