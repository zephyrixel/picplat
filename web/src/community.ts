import { managementOptions, request, requestJson } from './api'
import { readLocal, writeLocal } from './lib/localStorage'
import type {
  Collection,
  CollectionEdit,
  CollectionReceipt,
  CommentOrder,
  Counts,
  DiscussionPage,
  Target,
} from './types'

const collectionPath = (id: string) => '/api/collections/' + encodeURIComponent(id)
const jsonHeaders = { 'Content-Type': 'application/json' }

export function getCollection(id: string) {
  return requestJson<Collection>(collectionPath(id))
}

export function createCollection(edit: CollectionEdit) {
  return requestJson<{ collection: Collection; management_token: string }>('/api/collections', {
    method: 'POST',
    headers: jsonHeaders,
    body: JSON.stringify(edit),
    redirect: 'error',
  })
}

export function updateCollection(receipt: CollectionReceipt, edit: CollectionEdit) {
  const options = managementOptions(receipt)
  return requestJson<Collection>(collectionPath(receipt.id), {
    ...options,
    method: 'PATCH',
    headers: { ...options.headers, ...jsonHeaders },
    body: JSON.stringify(edit),
  })
}

export function deleteCollection(receipt: CollectionReceipt) {
  return request(collectionPath(receipt.id), { ...managementOptions(receipt), method: 'DELETE' })
}

// Keep the same token in this tab even if browser storage is disabled.
function visitorToken() {
  const saved = readLocal('picplat-visitor')
  if (saved) return saved
  const token = Array.from(crypto.getRandomValues(new Uint8Array(24)), (b) => b.toString(16).padStart(2, '0')).join('')
  writeLocal('picplat-visitor', token)
  return token
}

let visitor: string | undefined
const commentKey = (id: string) => 'picplat-comment:' + id
const recent = new Map<string, string>()
export const commentToken = (id: string) => recent.get(id) ?? readLocal(commentKey(id))

export function discussion(target: Target, id: string) {
  const visitorHeaders = { 'X-Visitor-Token': (visitor ??= visitorToken()) }
  const path = '/api/' + target + '/' + encodeURIComponent(id)
  return {
    read(sort: CommentOrder, cursor?: number) {
      const query = new URLSearchParams({ sort })
      if (cursor != null) query.set('cursor', String(cursor))
      return requestJson<DiscussionPage>(path + '/comments?' + query, { headers: visitorHeaders, redirect: 'error' })
    },
    like(liked: boolean) {
      return requestJson<Counts & { liked: boolean }>(path + '/like', {
        method: liked ? 'PUT' : 'DELETE',
        headers: visitorHeaders,
        redirect: 'error',
      })
    },
    async post(body: string, nickname: string, parent_id?: string) {
      const receipt = await requestJson<{ id: string; management_token: string }>(path + '/comments', {
        method: 'POST',
        headers: jsonHeaders,
        body: JSON.stringify({ body, nickname, parent_id }),
      })
      recent.set(receipt.id, receipt.management_token)
      writeLocal(commentKey(receipt.id), receipt.management_token)
    },
    async remove(id: string, management_token: string) {
      await request('/api/comments/' + encodeURIComponent(id), {
        ...managementOptions({ management_token }),
        method: 'DELETE',
      })
      recent.delete(id)
      writeLocal(commentKey(id), null)
    },
  }
}
