import { DownloadSimpleIcon } from '@phosphor-icons/react/DownloadSimple'
import { UploadSimpleIcon } from '@phosphor-icons/react/UploadSimple'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Receipts } from '../hooks/useReceipts'
import { downloadBackup, readBackup } from '../lib/receiptBackup'
import { notify } from './Toast'

export function BackupActions({ receipts }: { receipts: Receipts }) {
  const { t } = useTranslation()
  const input = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)

  const restore = async (file: File) => {
    setBusy(true)
    try {
      const entries = await readBackup(file)
      try {
        const count = await receipts.restore(entries)
        notify.success('local.imported', { count })
      } catch {
        notify.error('local.writeFailed')
      }
    } catch {
      notify.error('local.invalidFile')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="backup-actions">
      <button className="secondary-btn" disabled={busy || receipts.loading} onClick={() => input.current?.click()}>
        <UploadSimpleIcon size={17} />
        {t('local.import')}
      </button>
      <input
        type="file"
        accept=".json,application/json"
        hidden
        ref={input}
        aria-label={t('local.import')}
        onChange={(event) => {
          const file = event.target.files?.[0]
          event.target.value = ''
          if (file) void restore(file)
        }}
      />
      <button
        className="small-btn"
        disabled={busy || receipts.loading || (!receipts.records.size && !receipts.collections.size)}
        onClick={() => downloadBackup([...receipts.records.values()], [...receipts.collections.values()])}
      >
        <DownloadSimpleIcon size={17} />
        {t('local.export')}
      </button>
    </div>
  )
}
