import { CloudArrowUpIcon } from '@phosphor-icons/react/CloudArrowUp'
import { FolderOpenIcon } from '@phosphor-icons/react/FolderOpen'
import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { useDropzone } from 'react-dropzone'
import { fileKind, mediaAccept } from '../lib/mediaFormats'
import { notify } from './Toast'

export function UploadDropzone({ onFiles }: { onFiles: (files: File[]) => void }) {
  const { t } = useTranslation()
  const { getRootProps, getInputProps, open, isDragActive } = useDropzone({
    accept: mediaAccept,
    multiple: true,
    noClick: true,
    onDropAccepted: onFiles,
    onDropRejected: () => notify.error('upload.skipped'),
  })
  useEffect(() => {
    const onPaste = (event: ClipboardEvent) => {
      const files = Array.from(event.clipboardData?.files ?? []).filter(fileKind)
      if (files.length) {
        event.preventDefault()
        onFiles(files)
        notify.success('upload.pasted', { count: files.length })
      }
    }
    window.addEventListener('paste', onPaste)
    return () => window.removeEventListener('paste', onPaste)
  }, [onFiles])

  return (
    <div
      {...getRootProps({ role: 'group', 'aria-label': t('upload.drop') })}
      className={`dropzone relative isolate overflow-hidden text-center ${isDragActive ? 'dragging' : ''}`}
    >
      <svg className="waves" viewBox="0 0 1100 150" preserveAspectRatio="none" aria-hidden="true">
        <path d="M0 24C120 27 155 137 387 150H0ZM1100 63C960 46 905 145 746 150H1100Z" />
        <path d="M0 91C99 65 190 168 299 150H0ZM1100 12C982 56 998 136 830 150H1100Z" />
        <path d="M0 55C120 49 137 146 322 151M818 151C940 144 1015 69 1100 89" fill="none" stroke="currentColor" />
      </svg>
      <div className="upload-icon mx-auto grid place-items-center text-sage">
        <CloudArrowUpIcon size={38} weight="duotone" />
      </div>
      <h2>{t('upload.drop')}</h2>
      <p className="upload-choice flex flex-wrap items-center justify-center text-muted">
        <button className="small-btn" onClick={open}>
          <FolderOpenIcon size={19} weight="duotone" />
          {t('upload.choose')}
        </button>
        <span>{t('upload.paste')}</span>
      </p>
      <small className="block text-muted">{t('upload.formats')}</small>
      <input {...getInputProps()} aria-label={t('upload.choose')} />
    </div>
  )
}
