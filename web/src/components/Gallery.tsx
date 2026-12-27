import { useVirtualizer } from '@tanstack/react-virtual'
import { AlertCircle, Images, Loader2, RefreshCw, Search, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { ImageItem, LibraryCatalog, SortMode } from '../types'
import { shareLink } from '../utils'
import { BulkOrganizer } from './BulkOrganizer'
import { ImageCard } from './ImageCard'
import { LibraryControls } from './LibraryControls'

type OrganizeBody = { keys: string[]; album_id?: number; clear_album?: boolean; folder?: string; tags?: string[] }
type Props = {
  items: ImageItem[]; loading: boolean; loadingMore: boolean; hasMore: boolean; error: string
  query: string; sort: SortMode; album?: number; tag?: string; folder?: string; catalog: LibraryCatalog
  selected: Set<string>; onQuery: (value: string) => void; onSort: (value: SortMode) => void
  onAlbum: (value?: number) => void; onTag: (value?: string) => void; onFolder: (value?: string) => void
  onRefresh: () => void; onLoadMore: () => void; onSelect: (key: string, checked: boolean) => void
  onOpen: (item: ImageItem) => void; onDeleteSelected: () => void; onCopyLink: (url: string) => void
  onCreateAlbum: (name: string) => Promise<void>; onDeleteAlbum: (id: number) => Promise<void>
  onCreateTag: (name: string) => Promise<void>; onDeleteTag: (id: number) => Promise<void>
  onOrganize: (body: OrganizeBody) => Promise<void>
}

function VirtualGallery({ items, hasMore, loadingMore, onLoadMore, selected, onSelect, onOpen, onCopyLink }: Pick<Props, 'items'|'hasMore'|'loadingMore'|'onLoadMore'|'selected'|'onSelect'|'onOpen'|'onCopyLink'>) {
  const parentRef = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const element = parentRef.current
    if (!element) return
    const observer = new ResizeObserver(entries => setWidth(entries[0]?.contentRect.width ?? 0))
    observer.observe(element)
    setWidth(element.clientWidth)
    return () => observer.disconnect()
  }, [])
  const columns = Math.max(1, Math.floor((width + 14) / 224))
  const rows = Math.ceil(items.length / columns)
  const rowVirtualizer = useVirtualizer({ count: rows, getScrollElement: () => parentRef.current, estimateSize: () => 315, overscan: 4 })
  const virtualRows = rowVirtualizer.getVirtualItems()
  useEffect(() => {
    const last = virtualRows[virtualRows.length - 1]
    if (last && last.index >= rows - 2 && hasMore && !loadingMore) onLoadMore()
  }, [virtualRows, rows, hasMore, loadingMore, onLoadMore])
  return <><div className="gallery-viewport" ref={parentRef}><div className="gallery-virtual-content" style={{ height: `${rowVirtualizer.getTotalSize()}px` }}>{virtualRows.map(row => <div key={row.key} ref={element => { if (element) rowVirtualizer.measureElement(element) }} data-index={row.index} className="gallery-virtual-row" style={{ transform: `translateY(${row.start}px)`, gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}>{Array.from({ length: columns }, (_, column) => items[row.index * columns + column]).map((item, column) => item ? <ImageCard key={item.key} item={item} selected={selected.has(item.key)} onSelect={checked => onSelect(item.key, checked)} onOpen={() => onOpen(item)} onCopy={() => onCopyLink(shareLink(item))}/> : <div key={`empty-${column}`}/>)}</div>)}</div></div>{loadingMore && <div className="virtual-loading"><Loader2 className="spin" size={15}/>正在加载更多…</div>}</>
}

export function Gallery(props: Props) {
  const { items, loading, loadingMore, hasMore, error, query, sort, album, tag, folder, catalog, selected, onQuery, onSort, onAlbum, onTag, onFolder, onRefresh, onLoadMore, onSelect, onOpen, onDeleteSelected, onCopyLink, onCreateAlbum, onDeleteAlbum, onCreateTag, onDeleteTag, onOrganize } = props
  const selectedKeys = useMemo(() => Array.from(selected), [selected])
  const hasFilter = Boolean(query || album || tag || folder)
  return <section className="library"><div className="section-head"><div><div className="section-title"><h2>图库</h2><span>{items.length} 张图片</span></div><p>所有上传内容都存储在你的 S3 存储桶中</p></div><div className="library-tools"><label className="search"><Search size={16}/><input value={query} onChange={event => onQuery(event.target.value)} placeholder="搜索文件名、标签或相册" aria-label="搜索文件名、标签或相册"/></label><select value={sort} onChange={event => onSort(event.target.value as SortMode)} aria-label="排序"><option value="newest">最新上传</option><option value="oldest">最早上传</option><option value="largest">文件最大</option></select><button className="icon-btn bordered" onClick={onRefresh} aria-label="刷新"><RefreshCw size={17}/></button></div></div><LibraryControls catalog={catalog} album={album} tag={tag} folder={folder} onAlbum={onAlbum} onTag={onTag} onFolder={onFolder} onCreateAlbum={onCreateAlbum} onDeleteAlbum={onDeleteAlbum} onCreateTag={onCreateTag} onDeleteTag={onDeleteTag}/>{selected.size > 0 && <><div className="bulkbar"><span>已选择 {selected.size} 项</span><button className="danger-btn" onClick={onDeleteSelected}><Trash2 size={15}/>删除选中</button></div><BulkOrganizer selected={selectedKeys} albums={catalog.albums} onApply={onOrganize}/></>}{error && <div className="notice"><AlertCircle size={18}/><div><strong>图库暂不可用</strong><p>{error}</p></div><button className="icon-btn" onClick={onRefresh} aria-label="重新加载图库"><RefreshCw size={16}/></button></div>}{loading ? <div className="empty"><Loader2 className="spin" size={30}/><p>正在加载图库…</p></div> : !items.length && !error ? <div className="empty"><div className="empty-icon"><Images size={28}/></div><h3>{hasFilter ? '没有找到匹配图片' : '图库还是空的'}</h3><p>{hasFilter ? '换个筛选条件试试看' : '上传你的第一张图片，它会出现在这里'}</p></div> : <VirtualGallery items={items} hasMore={hasMore} loadingMore={loadingMore} onLoadMore={onLoadMore} selected={selected} onSelect={onSelect} onOpen={onOpen} onCopyLink={onCopyLink}/>}</section>
}
