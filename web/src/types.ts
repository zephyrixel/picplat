export type ImageItem = {
  key: string
  url: string
  size: number
  uploaded_at: string
  content_type?: string
  thumbnail_url?: string
  width?: number
  height?: number
}
export type SortMode = 'newest' | 'oldest' | 'largest'
export type UploadStatus = 'queued' | 'uploading' | 'done' | 'error'
export type UploadItem = { id: string; file: File; progress: number; status: UploadStatus; error?: string; result?: ImageItem }
