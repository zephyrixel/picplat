import { HeartIcon } from '@phosphor-icons/react/Heart'
import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { commentToken, discussion } from '../community'
import { errorCode, type ErrorCode } from '../lib/apiError'
import type { CommentItem, CommentOrder, Counts, DiscussionPage, Target } from '../types'
import { formatDate } from '../utils'
import { ReportForm } from './ReportForm'

type Props = {
  target: Target
  item: Counts & { id: string }
  onCounts?: (value: Counts) => void
}

export function Discussion({ target, item, onCounts }: Props) {
  const { t } = useTranslation()
  const api = useMemo(() => discussion(target, item.id), [target, item.id])
  const [page, setPage] = useState<DiscussionPage>()
  const [sort, setSort] = useState<CommentOrder>('newest')
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState<ErrorCode>()
  const [nickname, setNickname] = useState('')
  const [body, setBody] = useState('')
  const [reply, setReply] = useState<CommentItem>()
  const editor = useRef<HTMLTextAreaElement>(null)

  function updateCounts({ like_count, comment_count }: Counts) {
    onCounts?.({ like_count, comment_count })
  }

  useEffect(() => {
    let active = true
    api
      .read('newest')
      .then((result) => {
        if (active) {
          setPage(result)
          updateCounts(result)
        }
      })
      .catch((error) => {
        if (active) setError(errorCode(error))
      })
      .finally(() => {
        if (active) setBusy(false)
      })
    return () => {
      active = false
    }
  }, [api])

  async function act(action: () => Promise<void>) {
    if (busy) return
    setBusy(true)
    setError(undefined)
    try {
      await action()
    } catch (error) {
      setError(errorCode(error))
    } finally {
      setBusy(false)
    }
  }

  async function read(order: CommentOrder, cursor?: number) {
    const result = await api.read(order, cursor)
    setSort(order)
    setPage(cursor && page ? { ...result, items: [...page.items, ...result.items] } : result)
    updateCounts(result)
  }

  const like = () =>
    act(async () => {
      if (!page) return
      const result = await api.like(!page.liked)
      setPage({ ...page, ...result })
      updateCounts(result)
    })

  const valid = !!body.trim() && Array.from(body.trim()).length <= 1000 && Array.from(nickname.trim()).length <= 32
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!valid) return
    void act(async () => {
      await api.post(body.trim(), nickname.trim(), reply?.id)
      setBody('')
      setReply(undefined)
      await read(sort)
    })
  }

  const remove = (id: string, token: string) => {
    if (!confirm(t('social.confirmDelete'))) return
    void act(async () => {
      await api.remove(id, token)
      if (reply?.id === id) setReply(undefined)
      await read(sort)
    })
  }

  return (
    <section className="discussion" aria-label={t('social.title')}>
      <div className="discussion-head">
        <button className="secondary-btn like-btn" aria-pressed={!!page?.liked} disabled={busy || !page} onClick={like}>
          <HeartIcon size={18} weight={page?.liked ? 'fill' : 'regular'} />
          {t(page?.liked ? 'social.unlike' : 'social.like')} · {page?.like_count ?? item.like_count}
        </button>
        <strong>{t('social.comments', { count: page?.comment_count ?? item.comment_count })}</strong>
        <select
          className="field"
          aria-label={t('social.sort')}
          value={sort}
          disabled={busy}
          onChange={(event) => void act(() => read(event.target.value as CommentOrder))}
        >
          <option value="newest">{t('gallery.newest')}</option>
          <option value="oldest">{t('gallery.oldest')}</option>
        </select>
      </div>
      <form className="comment-form" onSubmit={submit}>
        {reply && (
          <div className="reply-target">
            <span>
              {t('social.replyTo', { name: reply.nickname || t('social.anonymous') })} · {reply.body}
            </span>
            <button type="button" className="ghost-btn" onClick={() => setReply(undefined)}>
              {t('app.cancel')}
            </button>
          </div>
        )}
        <textarea
          className="field"
          ref={editor}
          rows={2}
          value={body}
          onChange={(event) => setBody(event.target.value)}
          aria-label={t('social.body')}
          placeholder={t('social.hint')}
          required
        />
        <div className="comment-actions">
          <input
            className="field"
            value={nickname}
            onChange={(event) => setNickname(event.target.value)}
            aria-label={t('social.nickname')}
            placeholder={t('social.nickname')}
          />
          <button className="small-btn" disabled={busy || !valid}>
            {t(reply ? 'social.sendReply' : 'social.post')}
          </button>
        </div>
      </form>
      {error && (
        <p className="error-text" role="alert">
          {t(`errors.${error}`)}
          <button className="ghost-btn" onClick={() => void act(() => read(sort))}>
            {t('gallery.refresh')}
          </button>
        </p>
      )}
      <ol className="comment-list">
        {page?.items.map((comment) => {
          const token = commentToken(comment.id)
          return (
            <li key={comment.id}>
              <div className="comment-meta">
                <strong>{comment.nickname || t('social.anonymous')}</strong>
                <time dateTime={comment.created_at}>{formatDate(comment.created_at)}</time>
              </div>
              {comment.parent_id && (
                <blockquote>
                  {t('social.replyTo', { name: comment.parent_nickname || t('social.anonymous') })} ·{' '}
                  {comment.parent_body}
                </blockquote>
              )}
              <p>{comment.body}</p>
              <div className="comment-actions">
                {!comment.parent_id && (
                  <button
                    className="ghost-btn"
                    onClick={() => {
                      setReply(comment)
                      editor.current?.focus()
                    }}
                  >
                    {t('social.reply')}
                  </button>
                )}
                {token && (
                  <button className="ghost-btn" disabled={busy} onClick={() => remove(comment.id, token)}>
                    {t('social.delete')}
                  </button>
                )}
                <ReportForm id={comment.id} comment />
              </div>
            </li>
          )
        })}
      </ol>
      {page?.next_cursor != null && (
        <button
          className="secondary-btn"
          disabled={busy}
          onClick={() => void act(() => read(sort, page.next_cursor ?? undefined))}
        >
          {t('gallery.loadMore')}
        </button>
      )}
    </section>
  )
}
