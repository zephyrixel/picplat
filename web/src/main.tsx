import './i18n'
import { IconContext } from '@phosphor-icons/react/dist/lib/context'
import type { ParseKeys } from 'i18next'
import { useOnline } from './hooks/useOnline'
import { useEffect, useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Gallery } from './components/Gallery'
import { Hero, Layout, OfflineNotice } from './components/Layout'
import { Lightbox } from './components/Lightbox'
import { ToastHost, notify } from './components/Toast'
import { UploadPanel } from './components/UploadPanel'
import { useGallery } from './hooks/useGallery'
import { useTheme } from './hooks/useTheme'
import type { SortMode } from './types'
import './styles.css'

function App() {
  const online = useOnline()
  const { dark, toggleTheme } = useTheme()
  const gallery = useGallery()
  const [query, setQuery] = useState('')
  const [sort, setSort] = useState<SortMode>('newest')
  const [previewKey, setPreviewKey] = useState<string | null>(null)
  const filters = useMemo(() => ({ query, sort }), [query, sort])
  useEffect(() => {
    if (!online) return
    void gallery.load(filters)
  }, [online, gallery.load, filters])
  const preview = gallery.items.find((item) => item.id === previewKey) ?? null
  const copy = async (text: string, label: ParseKeys = 'share.direct') => {
    try {
      await navigator.clipboard.writeText(text)
      notify.success('share.copied', { label })
    } catch {
      notify.error('share.failed')
    }
  }
  return (
    <>
      <Layout dark={dark} onToggleTheme={toggleTheme} inert={online && !!preview}>
        <Hero />
        {!online && <OfflineNotice />}
        <UploadPanel
          online={online}
          onUploaded={(item) => {
            if (!query && sort === 'newest') gallery.add(item)
            else if (item.visibility === 'public') void gallery.load(filters)
          }}
        />
        {online && (
          <Gallery
            items={gallery.items}
            loading={gallery.loading}
            loadingMore={gallery.loadingMore}
            hasMore={Boolean(gallery.nextCursor)}
            error={gallery.error}
            query={query}
            sort={sort}
            onQuery={setQuery}
            onSort={setSort}
            onRefresh={() => void gallery.load(filters)}
            onLoadMore={() => gallery.loadMore(filters)}
            onOpen={(item) => setPreviewKey(item.id)}
            onCopyLink={(url) => copy(url)}
          />
        )}
      </Layout>
      {online && preview && <Lightbox item={preview} onClose={() => setPreviewKey(null)} onCopy={copy} />}
      <ToastHost dark={dark} />
    </>
  )
}

createRoot(document.getElementById('root')!).render(
  <IconContext.Provider value={{ 'aria-hidden': true }}>
    <App />
  </IconContext.Provider>,
)
