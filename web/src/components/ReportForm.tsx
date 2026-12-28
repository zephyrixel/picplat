import { FlagIcon } from '@phosphor-icons/react/Flag'
import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { report } from '../api'
import { errorCode, type ErrorCode } from '../lib/apiError'
import { notify } from './Toast'

export function ReportForm({ id, comment = false, onSent }: { id: string; comment?: boolean; onSent?: () => void }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [reason, setReason] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<ErrorCode>()
  const valid = reason.trim().length > 0 && Array.from(reason.trim()).length <= 1000

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !valid) return
    setBusy(true)
    setError(undefined)
    try {
      await report(id, reason.trim(), comment ? 'comments' : 'media')
      setOpen(false)
      setReason('')
      setBusy(false)
      onSent?.()
      notify.success('report.sent')
    } catch (e) {
      setError(errorCode(e))
      setBusy(false)
    }
  }

  if (!open)
    return (
      <button className="ghost-btn" onClick={() => setOpen(true)}>
        <FlagIcon size={16} />
        {t(comment ? 'social.report' : 'report.open')}
      </button>
    )

  return (
    <form className="report-form" onSubmit={submit}>
      <label>
        {t('report.reason')}
        <textarea
          className="field"
          required
          autoFocus
          value={reason}
          onChange={(e) => setReason(e.target.value)}
          placeholder={t('report.hint')}
        />
      </label>
      <p>{t(comment ? 'social.confirmReport' : 'report.confirm')}</p>
      {error && (
        <p role="alert" className="error-text">
          {t(`errors.${error}`)}
        </p>
      )}
      <div className="form-actions">
        <button
          className="ghost-btn"
          type="button"
          disabled={busy}
          onClick={() => {
            setOpen(false)
            setReason('')
            setError(undefined)
          }}
        >
          {t('app.cancel')}
        </button>
        <button className="small-btn" disabled={busy || !valid}>
          {t('report.submit')}
        </button>
      </div>
    </form>
  )
}
