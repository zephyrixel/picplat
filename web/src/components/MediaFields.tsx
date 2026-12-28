import { TagIcon } from '@phosphor-icons/react/Tag'
import { useTranslation } from 'react-i18next'
import type { Visibility } from '../types'
import { parseTags, validTags } from '../lib/metadata'

export type Draft = { visibility: Visibility; tags: string }

export function MediaFields({
  draft,
  onChange,
  collection,
}: {
  draft: Draft
  collection?: boolean
  onChange: (draft: Draft) => void
}) {
  const { t } = useTranslation()
  const valid = validTags(parseTags(draft.tags))
  return (
    <div className="media-fields">
      <label className="publish">
        <input
          type="checkbox"
          role="switch"
          checked={draft.visibility === 'public'}
          onChange={(e) => onChange({ ...draft, visibility: e.target.checked ? 'public' : 'unlisted' })}
        />
        {t(collection ? 'collections.publish' : 'upload.publish')}
      </label>
      <label className="field tags-field">
        <TagIcon size={18} />
        <input
          aria-label={t('media.tags')}
          placeholder={t('media.tagsHint')}
          value={draft.tags}
          aria-invalid={!valid}
          onChange={(e) => onChange({ ...draft, tags: e.target.value })}
        />
      </label>
      {!valid && (
        <p role="alert" className="error-text">
          {t('media.invalidTags')}
        </p>
      )}
    </div>
  )
}
