export type ImageItem = {
  key: string
  url: string
  size: number
  uploaded_at: string
  content_type?: string
  thumbnail_url?: string
  variant_url?: string
  preview_url?: string
  expires_at?: number
  width?: number
  height?: number
  filename?: string
  album_id?: number
  album?: string
  folder?: string
  tags?: string[]
}
export type GalleryPage = { items: ImageItem[]; next_cursor?: string | null; has_more: boolean }
export type SortMode = 'newest' | 'oldest' | 'largest'
export type UploadStatus = 'queued' | 'uploading' | 'done' | 'error' | 'cancelled'
export type UploadItem = { id: string; file: File; progress: number; status: UploadStatus; error?: string; result?: ImageItem }
export type Album = { id: number; name: string; count: number }
export type Tag = { id: number; name: string; count: number }
export type LibraryCatalog = { albums: Album[]; tags: Tag[]; folders: string[] }
