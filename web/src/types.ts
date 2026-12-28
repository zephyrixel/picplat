import type { ErrorCode } from './lib/apiError'

export const mediaKinds = ['image', 'video', 'audio'] as const
export type MediaKind = (typeof mediaKinds)[number]

export type MediaItem = {
  id: string
  display_name: string
  visibility: Visibility
  download_url: string
  url: string
  size: number
  created_at: string
  content_type: string
  kind: MediaKind
  duration: number | null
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
export type GalleryPage = { items: MediaItem[]; next_cursor?: string | null; has_more: boolean }
export type SortMode = 'newest' | 'oldest' | 'largest'
export type UploadStatus = 'queued' | 'waiting' | 'uploading' | 'done' | 'error' | 'cancelled'
export type UploadOptions = Pick<MediaItem, 'visibility' | 'tags'>
export type MediaChanges = Partial<Pick<MediaItem, 'display_name' | 'visibility' | 'tags'>>
export type UploadItem = UploadOptions & {
  id: string
  file: File
  progress: number
  status: UploadStatus
  errorCode?: ErrorCode
  mediaId?: string
}
export type Visibility = 'unlisted' | 'public'
export type UploadReceipt = { media: MediaItem; management_token: string }
