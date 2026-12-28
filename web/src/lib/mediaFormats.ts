import { mediaKinds } from '../types'

// Match src/format.rs, including common extensions for the same containers.
// File names and browser MIME types only guide selection. The server inspects the bytes.
export const mediaFormats = {
  'image/png': ['.png', '.apng'],
  'image/jpeg': ['.jpg', '.jpeg', '.jpe', '.jfif'],
  'image/gif': ['.gif'],
  'image/webp': ['.webp'],
  'image/avif': ['.avif', '.avifs'],
  'image/bmp': ['.bmp'],
  'image/tiff': ['.tif', '.tiff'],
  'image/vnd.microsoft.icon': ['.ico'],
  'image/svg+xml': ['.svg'],
  'video/mp4': ['.mp4', '.m4v', '.f4v', '.f4p'],
  'video/quicktime': ['.mov', '.qt', '.mqv'],
  'video/webm': ['.webm'],
  'video/ogg': ['.ogv', '.ogm'],
  'video/matroska': ['.mkv', '.mk3d'],
  'video/x-msvideo': ['.avi'],
  'video/x-ms-wmv': ['.wmv'],
  'video/x-flv': ['.flv'],
  'video/3gpp': ['.3gp', '.3gpp'],
  'video/3gpp2': ['.3g2', '.3gpp2'],
  'video/mp2t': ['.ts', '.mts', '.m2ts'],
  'video/mpeg': ['.mpeg', '.mpg', '.mpe', '.m1v', '.m2v'],
  'audio/mpeg': ['.mp3', '.mp2'],
  'audio/ogg': ['.ogg', '.oga', '.opus', '.spx'],
  'audio/wav': ['.wav', '.wave'],
  'audio/flac': ['.flac'],
  'audio/mp4': ['.m4a', '.m4b', '.m4p', '.f4a', '.f4b'],
  'audio/aac': ['.aac', '.adts'],
  'audio/x-ms-wma': ['.wma'],
  'audio/x-aiff': ['.aif', '.aiff', '.aifc'],
  'audio/midi': ['.mid', '.midi'],
  'audio/matroska': ['.mka'],
}

// Keep wildcards separate. react-dropzone drops them when paired with extensions.
export const mediaAccept = { 'image/*': [], 'video/*': [], 'audio/*': [], ...mediaFormats }

export function fileKind(file: File) {
  const kind = mediaKinds.find((kind) => file.type.startsWith(kind + '/'))
  if (kind) return kind
  const extension = file.name.slice(file.name.lastIndexOf('.')).toLowerCase()
  const mime = Object.entries(mediaFormats).find(([, extensions]) => extensions.includes(extension))?.[0]
  return mediaKinds.find((kind) => mime?.startsWith(kind + '/'))
}
