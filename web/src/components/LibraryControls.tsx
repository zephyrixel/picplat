import { Folder, Library, Plus, Tag as TagIcon, Trash2 } from 'lucide-react'
import { useState } from 'react'
import type { LibraryCatalog } from '../types'

type Props = {
  catalog: LibraryCatalog
  album?: number
  tag?: string
  folder?: string
  onAlbum: (value?: number) => void
  onTag: (value?: string) => void
  onFolder: (value?: string) => void
  onCreateAlbum: (name: string) => Promise<void>
  onDeleteAlbum: (id: number) => Promise<void>
  onCreateTag: (name: string) => Promise<void>
  onDeleteTag: (id: number) => Promise<void>
}

export function LibraryControls({ catalog, album, tag, folder, onAlbum, onTag, onFolder, onCreateAlbum, onDeleteAlbum, onCreateTag, onDeleteTag }: Props) {
  const [open, setOpen] = useState(false)
  const [albumName, setAlbumName] = useState('')
  const [tagName, setTagName] = useState('')
  const submitAlbum = async (event: React.FormEvent) => { event.preventDefault(); if (!albumName.trim()) return; await onCreateAlbum(albumName.trim()); setAlbumName('') }
  const submitTag = async (event: React.FormEvent) => { event.preventDefault(); if (!tagName.trim()) return; await onCreateTag(tagName.trim()); setTagName('') }
  return <div className="library-filter-row">
    <label className="filter-select"><Library size={14}/><select value={album ?? ''} onChange={event => onAlbum(event.target.value ? Number(event.target.value) : undefined)} aria-label="按相册筛选"><option value="">所有相册</option>{catalog.albums.map(item => <option key={item.id} value={item.id}>{item.name} ({item.count})</option>)}</select></label>
    <label className="filter-select"><TagIcon size={14}/><select value={tag ?? ''} onChange={event => onTag(event.target.value || undefined)} aria-label="按标签筛选"><option value="">所有标签</option>{catalog.tags.map(item => <option key={item.id} value={item.name}>{item.name} ({item.count})</option>)}</select></label>
    <label className="filter-select"><Folder size={14}/><select value={folder ?? ''} onChange={event => onFolder(event.target.value || undefined)} aria-label="按文件夹筛选"><option value="">所有文件夹</option>{catalog.folders.map(item => <option key={item} value={item}>{item}</option>)}</select></label>
    <button className="secondary-btn library-manage-toggle" onClick={() => setOpen(value => !value)}>{open ? '收起管理' : '管理相册/标签'}</button>
    {open && <div className="library-manager">
      <form onSubmit={submitAlbum}><input value={albumName} onChange={event => setAlbumName(event.target.value)} placeholder="新相册名称" aria-label="新相册名称"/><button className="small-btn" type="submit"><Plus size={14}/>新建相册</button></form>
      <div className="library-manager-list">{catalog.albums.map(item => <div key={item.id}><span>{item.name} · {item.count}</span><button className="icon-btn" onClick={() => void onDeleteAlbum(item.id)} aria-label={`删除相册 ${item.name}`}><Trash2 size={14}/></button></div>)}</div>
      <form onSubmit={submitTag}><input value={tagName} onChange={event => setTagName(event.target.value)} placeholder="新标签名称" aria-label="新标签名称"/><button className="small-btn" type="submit"><Plus size={14}/>新建标签</button></form>
      <div className="library-manager-list">{catalog.tags.map(item => <div key={item.id}><span>#{item.name} · {item.count}</span><button className="icon-btn" onClick={() => void onDeleteTag(item.id)} aria-label={`删除标签 ${item.name}`}><Trash2 size={14}/></button></div>)}</div>
    </div>}
  </div>
}
