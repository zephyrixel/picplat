import { useCallback, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { toast } from 'sonner'
import { Gallery } from './components/Gallery'
import { AuthPanel } from './components/AuthPanel'
import { Hero, Layout } from './components/Layout'
import { Lightbox } from './components/Lightbox'
import { ToastHost } from './components/Toast'
import { UploadPanel } from './components/UploadPanel'
import { useGallery } from './hooks/useGallery'
import { useTheme } from './hooks/useTheme'
import type { SortMode } from './types'
import type { AuthInfo } from './api'
import './styles.css'

function App() {
  const { dark, toggleTheme } = useTheme()
  const notify = useCallback((message: string, kind: 'error'|'ok' = 'ok') => kind === 'error' ? toast.error(message) : toast.success(message), [])
  const gallery = useGallery(notify)
  const [query, setQuery] = useState('')
  const [sort, setSort] = useState<SortMode>('newest')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [previewKey, setPreviewKey] = useState<string | null>(null)
  const [authInfo, setAuthInfo] = useState<AuthInfo | null>(null)
  useEffect(() => { gallery.load(query, sort) }, [gallery.load, query, sort, authInfo?.authenticated])
  const preview = gallery.items.find(item => item.key === previewKey) ?? null
  const copy = async (text: string, label = '链接') => { try { await navigator.clipboard.writeText(text); notify(`${label}已复制`) } catch { notify('复制失败，请手动复制', 'error') } }
  const remove = async (keys: string[]) => { try { await gallery.remove(keys); setSelected(new Set()); setPreviewKey(null) } catch { /* hook already showed error */ } }
  return <><Layout dark={dark} onToggleTheme={toggleTheme} account={<AuthPanel onAuthChange={setAuthInfo} notify={notify}/>}> <Hero/><UploadPanel notify={notify} onUploaded={gallery.add}/><Gallery items={gallery.items} loading={gallery.loading} loadingMore={gallery.loadingMore} hasMore={Boolean(gallery.nextCursor)} error={gallery.error} query={query} sort={sort} selected={selected} onQuery={setQuery} onSort={setSort} onRefresh={() => gallery.load(query, sort)} onLoadMore={() => gallery.loadMore(query, sort)} onSelect={(key, checked) => setSelected(current => { const next = new Set(current); checked ? next.add(key) : next.delete(key); return next })} onOpen={item => setPreviewKey(item.key)} onDeleteSelected={() => remove(Array.from(selected))} onCopyLink={url => copy(url)}/></Layout>{preview && <Lightbox item={preview} onClose={() => setPreviewKey(null)} onCopy={copy} onDelete={() => remove([preview.key])}/>}<ToastHost dark={dark}/></>
}

createRoot(document.getElementById('root')!).render(<App />)
