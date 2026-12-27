import { useTranslation } from 'react-i18next'
import { UploadCloud } from 'lucide-react'
import { useDropzone } from 'react-dropzone'
import { notify } from './Toast'

export function UploadDropzone({ onFiles }: { onFiles: (files: File[]) => void }) {
  const { t } = useTranslation()
  const { getRootProps, getInputProps, open, isDragActive } = useDropzone({
    accept: { 'image/*': [] },
    multiple: true,
    noClick: true,
    onDropAccepted: onFiles,
    onDropRejected: () => notify.error('upload.skipped'),
  })
  return (
    <div {...getRootProps()} className={`dropzone ${isDragActive ? 'dragging' : ''}`}>
      <div className="upload-icon">
        <UploadCloud size={28} />
      </div>
      <h2>{t('upload.drop')}</h2>
      <p>
        <button className="text-btn" onClick={open}>
          {t('upload.choose')}
        </button>
        {t('upload.paste')}
      </p>
      <small>{t('upload.formats')}</small>
      <input {...getInputProps()} aria-label={t('upload.choose')} />
    </div>
  )
}
