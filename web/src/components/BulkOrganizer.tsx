import { FolderOpenIcon } from '@phosphor-icons/react/FolderOpen'
import { StackIcon } from '@phosphor-icons/react/Stack'
import { TagIcon } from '@phosphor-icons/react/Tag'
import { useTranslation } from 'react-i18next'
import { useState } from 'react'
import type { Album } from '../types'

type Props = {
  selected: string[]
  albums: Album[]
  onApply: (body: {
    keys: string[]
    album_id?: number
    clear_album?: boolean
    folder?: string
    tags?: string[]
  }) => Promise<void>
}

export function BulkOrganizer({ selected, albums, onApply }: Props) {
  const { t } = useTranslation()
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
      const body: { keys: string[]; album_id?: number; clear_album?: boolean; folder?: string; tags?: string[] } = {
        keys: selected,
      }
      if (album === 'clear') body.clear_album = true
      else if (album) body.album_id = Number(album)
      if (applyFolder) body.folder = folder
      if (applyTags)
        body.tags = tags
          .split(',')
          .map((value) => value.trim())
          .filter(Boolean)
      if (Object.keys(body).length === 1) return
      await onApply(body)
      setAlbum('')
      setFolder('')
      setTags('')
      setApplyFolder(false)
      setApplyTags(false)
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="organizer">
      <strong>
        <StackIcon size={15} />
        {t('library.organize', { count: selected.length })}
      </strong>
      <label>
        <select value={album} onChange={(event) => setAlbum(event.target.value)} aria-label={t('library.move')}>
          <option value="">{t('library.keep')}</option>
          <option value="clear">{t('library.clear')}</option>
          {albums.map((item) => (
            <option key={item.id} value={item.id}>
              {item.name}
            </option>
          ))}
        </select>
      </label>
      <label className="organizer-field">
        <input
          type="checkbox"
          aria-label={t('library.changeFolder')}
          checked={applyFolder}
          onChange={(event) => setApplyFolder(event.target.checked)}
        />
        <FolderOpenIcon size={14} />
        <input
          value={folder}
          onChange={(event) => setFolder(event.target.value)}
          aria-label={t('library.path')}
          placeholder={t('library.path')}
          disabled={!applyFolder}
        />
      </label>
      <label className="organizer-field">
        <input
          type="checkbox"
          aria-label={t('library.changeTags')}
          checked={applyTags}
          onChange={(event) => setApplyTags(event.target.checked)}
        />
        <TagIcon size={14} />
        <input
          value={tags}
          onChange={(event) => setTags(event.target.value)}
          aria-label={t('library.tagList')}
          placeholder={t('library.tagList')}
          disabled={!applyTags}
        />
      </label>
      <button className="small-btn" onClick={() => void apply()} disabled={busy}>
        {busy ? t('library.saving') : t('library.apply')}
      </button>
    </div>
  )
}
