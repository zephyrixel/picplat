import { FolderInput, Move, Tags } from 'lucide-react'
import { useState } from 'react'
import type { Album } from '../types'

type Props = { selected: string[]; albums: Album[]; onApply: (body: { keys: string[]; album_id?: number; clear_album?: boolean; folder?: string; tags?: string[] }) => Promise<void> }

export function BulkOrganizer({ selected, albums, onApply }: Props) {
  const [album, setAlbum] = useState('')
  const [folder, setFolder] = useState('')
  const [applyFolder, setApplyFolder] = useState(false)
  const [tags, setTags] = useState('')
  const [applyTags, setApplyTags] = useState(false)
  const [busy, setBusy] = useState(false)
  if (!selected.length) return null
  const apply = async () => {
    setBusy(true)
    try {
      const body: { keys: string[]; album_id?: number; clear_album?: boolean; folder?: string; tags?: string[] } = { keys: selected }
      if (album === 'clear') body.clear_album = true
      else if (album) body.album_id = Number(album)
      if (applyFolder) body.folder = folder
      if (applyTags) body.tags = tags.split(',').map(value => value.trim()).filter(Boolean)
      if (Object.keys(body).length === 1) return
      await onApply(body)
      setAlbum(''); setFolder(''); setTags(''); setApplyFolder(false); setApplyTags(false)
    } finally { setBusy(false) }
  }
  return <div className="organizer"><strong><Move size={15}/>整理 {selected.length} 项</strong><label><select value={album} onChange={event => setAlbum(event.target.value)} aria-label="移动到相册"><option value="">相册不变</option><option value="clear">移出相册</option>{albums.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label><label className="organizer-field"><input type="checkbox" checked={applyFolder} onChange={event => setApplyFolder(event.target.checked)}/><FolderInput size={14}/><input value={folder} onChange={event => setFolder(event.target.value)} placeholder="文件夹路径" disabled={!applyFolder}/></label><label className="organizer-field"><input type="checkbox" checked={applyTags} onChange={event => setApplyTags(event.target.checked)}/><Tags size={14}/><input value={tags} onChange={event => setTags(event.target.value)} placeholder="标签，用逗号分隔" disabled={!applyTags}/></label><button className="small-btn" onClick={() => void apply()} disabled={busy}>{busy ? '保存中…' : '应用整理'}</button></div>
}
