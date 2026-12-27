import { useEffect, useState } from 'react'
export function useTheme() {
  const [dark, setDark] = useState(() => localStorage.getItem('picplat-theme') !== 'light')
  useEffect(() => { document.documentElement.dataset.theme = dark ? 'dark' : 'light'; localStorage.setItem('picplat-theme', dark ? 'dark' : 'light') }, [dark])
  return { dark, toggleTheme: () => setDark(value => !value) }
}
