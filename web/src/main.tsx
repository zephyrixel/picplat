import './i18n'
import { IconContext } from '@phosphor-icons/react/dist/lib/context'
import { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { useTranslation } from 'react-i18next'
import { Gallery } from './components/Gallery'
import { Hero, Layout, OfflineNotice } from './components/Layout'
import { Lightbox } from './components/Lightbox'
import { MyUploads } from './components/MyUploads'
import { ToastHost } from './components/Toast'
import { UploadPanel } from './components/UploadPanel'
import { useGallery } from './hooks/useGallery'
import { useOnline } from './hooks/useOnline'
import { useReceipts } from './hooks/useReceipts'
import { useTheme } from './hooks/useTheme'
import { useView } from './hooks/useView'
import type { MediaItem } from './types'
import './styles.css'

function App() {
  const { t } = useTranslation()
  const view = useView()
  const online = useOnline()
  const { dark, toggleTheme } = useTheme()
  const receipts = useReceipts()
  const showGallery = online && view !== 'uploads'
  const { add, ...gallery } = useGallery(showGallery)
  const [preview, setPreview] = useState<MediaItem | null>(null)
  useEffect(() => {
    window.scrollTo(0, 0)
    setPreview(null)
  }, [view])
  useEffect(() => {
    if (!online) setPreview(null)
  }, [online])

  return (
    <>
      <Layout view={view} dark={dark} onToggleTheme={toggleTheme} inert={!!preview}>
        {view === 'upload' && <Hero />}
        {!online && <OfflineNotice />}
        {receipts.storageError && (
          <p className="notice" role="alert">
            {t('local.storageError')}
          </p>
        )}
        <UploadPanel
          active={view === 'upload'}
          online={online}
          receipts={receipts.records}
          onUploaded={async (receipt, queueId) => {
            await receipts.save(receipt, queueId)
            add(receipt.media)
          }}
        />
        {view === 'uploads' && <MyUploads receipts={receipts} online={online} onOpen={setPreview} />}
        {showGallery && <Gallery {...gallery} standalone={view === 'gallery'} onOpen={setPreview} />}
      </Layout>
      {preview && <Lightbox item={preview} canReport={showGallery} onClose={() => setPreview(null)} />}
      <ToastHost dark={dark} />
    </>
  )
}

createRoot(document.getElementById('root')!).render(
  <IconContext.Provider value={{ 'aria-hidden': true }}>
    <App />
  </IconContext.Provider>,
)
