import { FolderOpenIcon } from '@phosphor-icons/react/FolderOpen'
import { KeyIcon } from '@phosphor-icons/react/Key'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Receipts } from '../hooks/useReceipts'
import type { MediaItem } from '../types'
import { SavedCollections } from './Collections'
import { BackupActions } from './BackupActions'
import { ReceiptDialog, type ReceiptAction } from './ReceiptDialog'
import { ReceiptRow } from './ReceiptRow'

export function MyUploads({
  receipts,
  online,
  onOpen,
}: {
  receipts: Receipts
  online: boolean
  onOpen: (media: MediaItem) => void
}) {
  const { t } = useTranslation()
  const [selection, setSelection] = useState<ReceiptAction>()
  const items = useMemo(
    () => Array.from(receipts.records.values()).sort((a, b) => b.media.created_at.localeCompare(a.media.created_at)),
    [receipts.records],
  )
  return (
    <section className="library my-uploads" aria-label={t('local.title')}>
      <div className="section-head">
        <div>
          <div className="section-title">
            <h1>{t('local.title')}</h1>
            <span>{t('gallery.count', { count: items.length })}</span>
          </div>
          <p>{t('local.storage')}</p>
        </div>
        <BackupActions receipts={receipts} />
      </div>
      <div className="backup-note">
        <KeyIcon size={19} weight="duotone" />
        {t('local.backupHint')}
      </div>
      <SavedCollections receipts={receipts} />
      {receipts.loading ? (
        <div className="empty">{t('local.loading')}</div>
      ) : items.length ? (
        <div className="receipt-list">
          {items.map((receipt) => (
            <ReceiptRow
              receipt={receipt}
              key={receipt.media.id}
              online={online}
              onOpen={onOpen}
              onSave={receipts.save}
              onSelect={setSelection}
            />
          ))}
        </div>
      ) : (
        <div className="empty">
          <div className="empty-icon">
            <FolderOpenIcon size={34} weight="duotone" />
          </div>
          <h3>{t('local.empty')}</h3>
          <p>{t('local.first')}</p>
          <a className="small-btn mt-4" href="#upload">
            {t('app.upload')}
          </a>
        </div>
      )}
      {selection && (
        <ReceiptDialog
          selection={selection}
          receipts={receipts}
          online={online}
          onClose={() => setSelection(undefined)}
        />
      )}
    </section>
  )
}
