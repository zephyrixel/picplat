import { HeartIcon } from '@phosphor-icons/react/Heart'
import { ChatCircleIcon } from '@phosphor-icons/react/ChatCircle'
import { useTranslation } from 'react-i18next'
import type { Counts } from '../types'

export function ActivityCounts({ item }: { item: Counts }) {
  const { t } = useTranslation()
  return (
    <div className="activity-counts">
      <span aria-label={t('social.likes', { count: item.like_count })}>
        <HeartIcon size={15} />
        {item.like_count}
      </span>
      <span aria-label={t('social.comments', { count: item.comment_count })}>
        <ChatCircleIcon size={15} />
        {item.comment_count}
      </span>
    </div>
  )
}
