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
}
export type GalleryPage = { items: ImageItem[]; next_cursor?: string | null; has_more: boolean }
export type SortMode = 'newest' | 'oldest' | 'largest'
export type UploadStatus = 'queued' | 'uploading' | 'done' | 'error' | 'cancelled'
export type UploadItem = { id: string; file: File; progress: number; status: UploadStatus; error?: string; result?: ImageItem }
