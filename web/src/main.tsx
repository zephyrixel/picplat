import './i18n'
import { IconContext } from '@phosphor-icons/react/dist/lib/context'
import type { ParseKeys } from 'i18next'
import { useOnline } from './hooks/useOnline'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Gallery } from './components/Gallery'
import { AuthPanel } from './components/AuthPanel'
import { Hero, Layout, OfflineNotice } from './components/Layout'
import { Lightbox } from './components/Lightbox'
import { ToastHost, notify } from './components/Toast'
import { UploadPanel } from './components/UploadPanel'
import { useGallery } from './hooks/useGallery'
import { useTheme } from './hooks/useTheme'
import { createAlbum, createTag, deleteAlbum, deleteTag, getLibrary, organizeImages } from './api'
import type { LibraryCatalog, SortMode } from './types'
import './styles.css'

function App() {
  const online = useOnline()
  const { dark, toggleTheme } = useTheme()
  const gallery = useGallery()
  const [query, setQuery] = useState('')
  const [sort, setSort] = useState<SortMode>('newest')
  const [album, setAlbum] = useState<number>()
  const [tag, setTag] = useState<string>()
  const [folder, setFolder] = useState<string>()
  const [catalog, setCatalog] = useState<LibraryCatalog>({ albums: [], tags: [], folders: [] })
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [previewKey, setPreviewKey] = useState<string | null>(null)
  const [authenticated, setAuthenticated] = useState(false)
  const filters = useMemo(() => ({ query, sort, album, tag, folder }), [query, sort, album, tag, folder])
  const refreshCatalog = useCallback(async () => {
    try {
      setCatalog(await getLibrary())
    } catch {
      setCatalog({ albums: [], tags: [], folders: [] })
    }
  }, [])
  useEffect(() => {
    if (!online) return
    void gallery.load(filters)
  }, [online, gallery.load, filters, authenticated])
  useEffect(() => {
    if (online) void refreshCatalog()
    setSelected(new Set())
    setPreviewKey(null)
  }, [online, authenticated, refreshCatalog])
  const preview = gallery.items.find((item) => item.key === previewKey) ?? null
  const copy = async (text: string, label: ParseKeys = 'share.direct') => {
    try {
      await navigator.clipboard.writeText(text)
      notify.success('share.copied', { label })
    } catch {
      notify.error('share.failed')
    }
  }
  const remove = async (keys: string[]) => {
    try {
      await gallery.remove(keys)
      await refreshCatalog()
      setSelected(new Set())
      setPreviewKey(null)
    } catch {
      /* hook already showed error */
    }
  }
  const create = async (action: () => Promise<unknown>, message: ParseKeys) => {
    try {
      await action()
      await refreshCatalog()
      notify.success(message)
      return true
    } catch (error) {
      notify.requestError(error)
      return false
    }
  }
  const organize = async (body: Parameters<typeof organizeImages>[0]) => {
    if (await create(() => organizeImages(body), 'library.saved')) {
      await gallery.load(filters)
      setSelected(new Set())
    }
  }
  return (
    <>
      <Layout
        dark={dark}
        onToggleTheme={toggleTheme}
        inert={online && !!preview}
        account={online && <AuthPanel onAuthChange={setAuthenticated} />}
      >
        <Hero />
        {!online && <OfflineNotice />}
        <UploadPanel
          online={online}
          onUploaded={(item) => {
            gallery.add(item)
            void refreshCatalog()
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
            album={album}
            tag={tag}
            folder={folder}
            catalog={catalog}
            selected={selected}
            onQuery={setQuery}
            onSort={setSort}
            onAlbum={setAlbum}
            onTag={setTag}
            onFolder={setFolder}
            onRefresh={() => {
              void gallery.load(filters)
              void refreshCatalog()
            }}
            onLoadMore={() => gallery.loadMore(filters)}
            onSelect={(key, checked) =>
              setSelected((current) => {
                const next = new Set(current)
                checked ? next.add(key) : next.delete(key)
                return next
              })
            }
            onOpen={(item) => setPreviewKey(item.key)}
            onDeleteSelected={() => remove(Array.from(selected))}
            onCopyLink={(url) => copy(url)}
            onCreateAlbum={async (name) => {
              await create(() => createAlbum(name), 'library.albumCreated')
            }}
            onDeleteAlbum={async (id) => {
              if ((await create(() => deleteAlbum(id), 'library.albumDeleted')) && album === id) setAlbum(undefined)
            }}
            onCreateTag={async (name) => {
              await create(() => createTag(name), 'library.tagCreated')
            }}
            onDeleteTag={async (id) => {
              if (
                (await create(() => deleteTag(id), 'library.tagDeleted')) &&
                tag === catalog.tags.find((item) => item.id === id)?.name
              )
                setTag(undefined)
            }}
            onOrganize={organize}
          />
        )}
      </Layout>
      {online && preview && (
        <Lightbox
          item={preview}
          onClose={() => setPreviewKey(null)}
          onCopy={copy}
          onDelete={() => remove([preview.key])}
        />
      )}
      <ToastHost dark={dark} />
    </>
  )
}

createRoot(document.getElementById('root')!).render(
  <IconContext.Provider value={{ 'aria-hidden': true }}>
    <App />
  </IconContext.Provider>,
)
