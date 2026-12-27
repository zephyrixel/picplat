import { useTranslation } from 'react-i18next'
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

export function LibraryControls({
  catalog,
  album,
  tag,
  folder,
  onAlbum,
  onTag,
  onFolder,
  onCreateAlbum,
  onDeleteAlbum,
  onCreateTag,
  onDeleteTag,
}: Props) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [albumName, setAlbumName] = useState('')
  const [tagName, setTagName] = useState('')
  const submitAlbum = async (event: React.FormEvent) => {
    event.preventDefault()
    if (!albumName.trim()) return
    await onCreateAlbum(albumName.trim())
    setAlbumName('')
  }
  const submitTag = async (event: React.FormEvent) => {
    event.preventDefault()
    if (!tagName.trim()) return
    await onCreateTag(tagName.trim())
    setTagName('')
  }
  return (
    <div className="library-filter-row">
      <label className="filter-select">
        <Library size={14} />
        <select
          value={album ?? ''}
          onChange={(event) => onAlbum(event.target.value ? Number(event.target.value) : undefined)}
          aria-label={t('library.album')}
        >
          <option value="">{t('library.albums')}</option>
          {catalog.albums.map((item) => (
            <option key={item.id} value={item.id}>
              {item.name} ({item.count})
            </option>
          ))}
        </select>
      </label>
      <label className="filter-select">
        <TagIcon size={14} />
        <select
          value={tag ?? ''}
          onChange={(event) => onTag(event.target.value || undefined)}
          aria-label={t('library.tag')}
        >
          <option value="">{t('library.tags')}</option>
          {catalog.tags.map((item) => (
            <option key={item.id} value={item.name}>
              {item.name} ({item.count})
            </option>
          ))}
        </select>
      </label>
      <label className="filter-select">
        <Folder size={14} />
        <select
          value={folder ?? ''}
          onChange={(event) => onFolder(event.target.value || undefined)}
          aria-label={t('library.folder')}
        >
          <option value="">{t('library.folders')}</option>
          {catalog.folders.map((item) => (
            <option key={item} value={item}>
              {item}
            </option>
          ))}
        </select>
      </label>
      <button className="secondary-btn library-manage-toggle" onClick={() => setOpen((value) => !value)}>
        {open ? t('library.collapse') : t('library.manage')}
      </button>
      {open && (
        <div className="library-manager">
          <form onSubmit={submitAlbum}>
            <input
              value={albumName}
              onChange={(event) => setAlbumName(event.target.value)}
              placeholder={t('library.albumName')}
              aria-label={t('library.albumName')}
            />
            <button className="small-btn" type="submit">
              <Plus size={14} />
              {t('library.createAlbum')}
            </button>
          </form>
          <div className="library-manager-list">
            {catalog.albums.map((item) => (
              <div key={item.id}>
                <span>
                  {item.name} · {item.count}
                </span>
                <button
                  className="icon-btn"
                  onClick={() => void onDeleteAlbum(item.id)}
                  aria-label={t('library.deleteAlbum', { name: item.name })}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            ))}
          </div>
          <form onSubmit={submitTag}>
            <input
              value={tagName}
              onChange={(event) => setTagName(event.target.value)}
              placeholder={t('library.tagName')}
              aria-label={t('library.tagName')}
            />
            <button className="small-btn" type="submit">
              <Plus size={14} />
              {t('library.createTag')}
            </button>
          </form>
          <div className="library-manager-list">
            {catalog.tags.map((item) => (
              <div key={item.id}>
                <span>
                  #{item.name} · {item.count}
                </span>
                <button
                  className="icon-btn"
                  onClick={() => void onDeleteTag(item.id)}
                  aria-label={t('library.deleteTag', { name: item.name })}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  )
}
