// Preferences and multipart progress are best effort. Never let a blocked or
// full localStorage prevent displaying the app or returning an upload receipt.
export function readLocal(key: string) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

export function writeLocal(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
  } catch {
    // Keep the live session usable even without persistence.
  }
}
