import { useCallback, useEffect, useMemo, useState } from 'react'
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
import { createAlbum, createTag, deleteAlbum, deleteTag, getLibrary, organizeImages, type AuthInfo } from './api'
import type { LibraryCatalog, SortMode } from './types'
import './styles.css'

function App() {
  const { dark, toggleTheme } = useTheme()
  const notify = useCallback((message: string, kind: 'error'|'ok' = 'ok') => kind === 'error' ? toast.error(message) : toast.success(message), [])
  const gallery = useGallery(notify)
  const [query, setQuery] = useState('')
  const [sort, setSort] = useState<SortMode>('newest')
  const [album, setAlbum] = useState<number>()
  const [tag, setTag] = useState<string>()
  const [folder, setFolder] = useState<string>()
  const [catalog, setCatalog] = useState<LibraryCatalog>({ albums: [], tags: [], folders: [] })
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [previewKey, setPreviewKey] = useState<string | null>(null)
  const [authInfo, setAuthInfo] = useState<AuthInfo | null>(null)
  const filters = useMemo(() => ({ query, sort, album, tag, folder }), [query, sort, album, tag, folder])
  const refreshCatalog = useCallback(async () => { try { setCatalog(await getLibrary()) } catch { setCatalog({ albums: [], tags: [], folders: [] }) } }, [])
  useEffect(() => { gallery.load(filters); void refreshCatalog() }, [gallery.load, filters, refreshCatalog, authInfo?.authenticated])
  const preview = gallery.items.find(item => item.key === previewKey) ?? null
  const copy = async (text: string, label = '链接') => { try { await navigator.clipboard.writeText(text); notify(`${label}已复制`) } catch { notify('复制失败，请手动复制', 'error') } }
  const remove = async (keys: string[]) => { try { await gallery.remove(keys); await refreshCatalog(); setSelected(new Set()); setPreviewKey(null) } catch { /* hook already showed error */ } }
  const create = async (action: () => Promise<unknown>, message: string) => { try { await action(); await refreshCatalog(); notify(message); return true } catch (error) { notify((error as Error).message, 'error'); return false } }
  const organize = async (body: Parameters<typeof organizeImages>[0]) => { if (await create(() => organizeImages(body), '整理已保存')) { await gallery.load(filters); setSelected(new Set()) } }
  return <><Layout dark={dark} onToggleTheme={toggleTheme} account={<AuthPanel onAuthChange={setAuthInfo} notify={notify}/>}> <Hero/><UploadPanel notify={notify} onUploaded={item => { gallery.add(item); void refreshCatalog() }}/><Gallery items={gallery.items} loading={gallery.loading} loadingMore={gallery.loadingMore} hasMore={Boolean(gallery.nextCursor)} error={gallery.error} query={query} sort={sort} album={album} tag={tag} folder={folder} catalog={catalog} selected={selected} onQuery={setQuery} onSort={setSort} onAlbum={setAlbum} onTag={setTag} onFolder={setFolder} onRefresh={() => gallery.load(filters)} onLoadMore={() => gallery.loadMore(filters)} onSelect={(key, checked) => setSelected(current => { const next = new Set(current); checked ? next.add(key) : next.delete(key); return next })} onOpen={item => setPreviewKey(item.key)} onDeleteSelected={() => remove(Array.from(selected))} onCopyLink={url => copy(url)} onCreateAlbum={async name => { await create(() => createAlbum(name), '相册已创建') }} onDeleteAlbum={async id => { if (await create(() => deleteAlbum(id), '相册已删除') && album === id) setAlbum(undefined) }} onCreateTag={async name => { await create(() => createTag(name), '标签已创建') }} onDeleteTag={async id => { if (await create(() => deleteTag(id), '标签已删除') && tag === catalog.tags.find(item => item.id === id)?.name) setTag(undefined) }} onOrganize={organize}/></Layout>{preview && <Lightbox item={preview} onClose={() => setPreviewKey(null)} onCopy={copy} onDelete={() => remove([preview.key])}/>}<ToastHost dark={dark}/></>
}

createRoot(document.getElementById('root')!).render(<App />)
