import type { ErrorCode } from './lib/apiError'

export type ImageItem = {
  id: string
  display_name: string
  visibility: Visibility
  download_url: string
  url: string
  size: number
  created_at: string
  content_type: string
  thumbnail_url?: string
  variant_url?: string
  preview_url?: string
  expires_at?: number
  width: number | null
  height: number | null
  tags: string[]
  moderation_status: 'approved' | 'rejected' | 'pending'
  transcode_status?: {
    status: 'pending' | 'running' | 'succeeded' | 'failed'
    attempts: number
  }
}
export type GalleryPage = { items: ImageItem[]; next_cursor?: string | null; has_more: boolean }
export type SortMode = 'newest' | 'oldest' | 'largest'
export type UploadStatus = 'queued' | 'uploading' | 'done' | 'error' | 'cancelled'
export type UploadItem = {
  id: string
  file: File
  visibility: Visibility
  progress: number
  status: UploadStatus
  errorCode?: ErrorCode
  result?: ImageItem
}
export type Visibility = 'unlisted' | 'public'
export type UploadReceipt = { media: ImageItem; management_token: string }
