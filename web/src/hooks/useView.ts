import { useSyncExternalStore, type MouseEvent } from 'react'

export type View = 'upload' | 'gallery' | 'uploads' | 'collections'

function subscribe(onChange: () => void) {
  window.addEventListener('hashchange', onChange)
  window.addEventListener('popstate', onChange)
  return () => {
    window.removeEventListener('hashchange', onChange)
    window.removeEventListener('popstate', onChange)
  }
}

export function navigate(url: string) {
  history.pushState(null, '', url)
  window.dispatchEvent(new PopStateEvent('popstate'))
}

// Keep the active upload queue mounted when moving between /c/:id and /.
export function follow(event: MouseEvent<HTMLAnchorElement>) {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return
  event.preventDefault()
  navigate(event.currentTarget.href)
}

export function useView(): { view: View; collectionId?: string; mediaId?: string } {
  const route = useSyncExternalStore(subscribe, () => location.pathname + location.hash)
  const collection = route.match(/^\/c\/([^/#]+)/)
  if (collection) return { view: 'collections', collectionId: collection[1] }
  const media = route.match(/#media\/([^/]+)$/)
  if (media) return { view: 'gallery', mediaId: media[1] }
  const key = location.hash.slice(1)
  return { view: key === 'gallery' || key === 'uploads' || key === 'collections' ? key : 'upload' }
}
