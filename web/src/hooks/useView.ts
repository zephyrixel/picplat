import { useSyncExternalStore } from 'react'

function currentView() {
  if (location.hash === '#gallery') return 'gallery'
  if (location.hash === '#uploads') return 'uploads'
  return 'upload'
}

function subscribe(onChange: () => void) {
  window.addEventListener('hashchange', onChange)
  return () => window.removeEventListener('hashchange', onChange)
}

// Hash routes keep the offline shell at / and preserve the active upload queue.
export function useView() {
  return useSyncExternalStore(subscribe, currentView)
}
export type View = ReturnType<typeof currentView>
