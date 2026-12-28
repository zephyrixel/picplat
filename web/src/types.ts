import type { ErrorCode } from './lib/apiError'

export const mediaKinds = ['image', 'video', 'audio'] as const
export type MediaKind = (typeof mediaKinds)[number]

export type Counts = { like_count: number; comment_count: number }
export type MediaItem = Counts & {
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
export type GalleryPage = Page<MediaItem>
export type Page<T> = { items: T[]; next_cursor?: string | null; has_more: boolean }
export type SortMode = 'newest' | 'oldest' | 'largest' | 'likes' | 'comments'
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

export type CollectionFields = {
  title: string
  description: string
  visibility: Visibility
  tags: string[]
}
export type CollectionSummary = Counts &
  CollectionFields & { id: string; url: string; created_at: string; item_count: number }
export type Collection = CollectionSummary & { items: MediaItem[] }
export type CollectionReceipt = { id: string; title: string; management_token: string }
export type CollectionEdit = Partial<CollectionFields> & {
  items?: { media_id: string; management_token?: string }[]
  confirm_unlisted?: boolean
}
export type CommentItem = {
  id: string
  body: string
  nickname: string
  created_at: string
  parent_id: string | null
  parent_nickname: string | null
  parent_body: string | null
}
export type CommentOrder = 'newest' | 'oldest'
export type DiscussionPage = Counts & {
  liked: boolean
  items: CommentItem[]
  next_cursor: number | null
}
export type Target = 'media' | 'collections'
