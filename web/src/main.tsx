import './i18n'
import { IconContext } from '@phosphor-icons/react/dist/lib/context'
import { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { useTranslation } from 'react-i18next'
import { getMedia } from './api'
import { CollectionPage } from './components/CollectionPage'
import { Collections } from './components/Collections'
import { Gallery } from './components/Gallery'
import { Hero, Layout, OfflineNotice } from './components/Layout'
import { Lightbox } from './components/Lightbox'
import { MyUploads } from './components/MyUploads'
import { notify, ToastHost } from './components/Toast'
import { UploadPanel } from './components/UploadPanel'
import { useGallery } from './hooks/useGallery'
import { useOnline } from './hooks/useOnline'
import { useReceipts } from './hooks/useReceipts'
import { useTheme } from './hooks/useTheme'
import { navigate, useView } from './hooks/useView'
import type { MediaItem, Counts } from './types'
import './styles.css'

function App() {
  const { t } = useTranslation()
  const { view, collectionId, mediaId } = useView()
  const online = useOnline()
  const { dark, toggleTheme } = useTheme()
  const receipts = useReceipts()
  const showGallery = online && (view === 'gallery' || view === 'upload')
  const { add, ...gallery } = useGallery(showGallery)
  const [preview, setPreview] = useState<{ item: MediaItem; onCounts?: (value: Counts) => void }>()
  const open = (item: MediaItem, onCounts?: (value: Counts) => void) => setPreview({ item, onCounts })
  useEffect(() => {
    window.scrollTo(0, 0)
    setPreview(undefined)
    if (!mediaId || !online) return
    let active = true
    getMedia(mediaId)
      .then((item) => {
        if (active) open(item)
      })
      .catch(() => {
        if (active) notify.error('errors.missing')
      })
    return () => {
      active = false
    }
  }, [view, collectionId, mediaId, online])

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
        {view === 'uploads' && <MyUploads receipts={receipts} online={online} onOpen={open} />}
        {view === 'collections' && !collectionId && <Collections receipts={receipts} online={online} />}
        {online && collectionId && (
          <CollectionPage key={collectionId} id={collectionId} receipts={receipts} onOpen={open} />
        )}
        {showGallery && <Gallery {...gallery} standalone={view === 'gallery'} onOpen={open} />}
      </Layout>
      {preview && (
        <Lightbox
          key={preview.item.id}
          item={preview.item}
          receipts={receipts}
          canReport={view !== 'uploads'}
          onCounts={preview.onCounts ?? ((counts) => gallery.updateCounts(preview.item.id, counts))}
          onClose={() => {
            setPreview(undefined)
            if (mediaId) navigate('/#gallery')
          }}
        />
      )}
      <ToastHost dark={dark} />
    </>
  )
}

createRoot(document.getElementById('root')!).render(
  <IconContext.Provider value={{ 'aria-hidden': true }}>
    <App />
  </IconContext.Provider>,
)
