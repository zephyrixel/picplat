import { CheckCircleIcon } from '@phosphor-icons/react/CheckCircle'
import { FileImageIcon } from '@phosphor-icons/react/FileImage'
import { MusicNotesIcon } from '@phosphor-icons/react/MusicNotes'
import { VideoCameraIcon } from '@phosphor-icons/react/VideoCamera'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { MediaKind } from '../types'

const icons = { image: FileImageIcon, video: VideoCameraIcon, audio: MusicNotesIcon }

export function QueuePreview({ file, kind, done }: { file: File; kind: MediaKind; done: boolean }) {
  const { t } = useTranslation()
  const Icon = icons[kind]
  const [frame, setFrame] = useState<string>()
  useEffect(() => {
    setFrame(undefined)
    if (kind === 'image' || (kind === 'video' && !('VideoDecoder' in window))) return
    const controller = new AbortController()
    let url: string | undefined
    import('../lib/queuePreview')
      .then(({ queuePreview }) => queuePreview(file, kind, controller.signal))
      .then((blob) => {
        if (!blob || controller.signal.aborted) return
        url = URL.createObjectURL(blob)
        setFrame(url)
      })
      .catch(() => {
        // Missing artwork and unsupported codecs keep the media icon.
      })
    return () => {
      controller.abort()
      if (url) URL.revokeObjectURL(url)
    }
  }, [file, kind])

  return (
    <span className="queue-preview" role="img" aria-label={t(`media.${kind}`)}>
      {frame ? <img src={frame} alt="" onError={() => setFrame(undefined)} /> : <Icon size={26} weight="duotone" />}
      {done && <CheckCircleIcon className="success" size={18} weight="fill" />}
    </span>
  )
}
