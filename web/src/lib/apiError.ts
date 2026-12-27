import type { en } from '../i18n/en'

export type ErrorCode = keyof typeof en.errors

// Keep server diagnostics and browser-specific error text out of the UI and IndexedDB.
const httpErrors: Record<number, ErrorCode> = {
  400: 'badRequest',
  401: 'unauthorized',
  403: 'forbidden',
  404: 'missing',
  409: 'conflict',
  413: 'limit',
  415: 'unsupported',
  422: 'rejected',
  429: 'rate',
  502: 'storage',
  503: 'unconfigured',
}

export class ApiError extends Error {
  constructor(readonly code: ErrorCode) {
    super(code)
  }

  static fromStatus(status: number, path?: string) {
    if (status === 401 && path === '/api/auth/login') return new ApiError('login')
    return new ApiError(httpErrors[status] ?? 'failed')
  }
}

export const errorCode = (error: unknown): ErrorCode => (error instanceof ApiError ? error.code : 'failed')
