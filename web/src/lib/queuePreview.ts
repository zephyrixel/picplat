import { imageSize } from 'image-size'
import {
  ADTS,
  BlobSource,
  CanvasSink,
  FLAC,
  Input,
  MATROSKA,
  MP3,
  MP4,
  MPEG_TS,
  OGG,
  QTFF,
  WAVE,
  WEBM,
} from 'mediabunny'

async function audioCover(input: Input) {
  const { images } = await input.getMetadataTags()
  const picture = images?.find((image) => image.kind === 'coverFront') ?? images?.[0]
  if (!picture || picture.data.byteLength > 8 * 1024 * 1024) return

  // Check the actual image header before decoding, not the MIME or dimensions in the audio tag.
  const { type, width, height } = imageSize(picture.data)
  if (type !== 'jpg' && type !== 'png' && type !== 'webp') return
  if (!width || !height || width > 4096 || height > 4096) return
  return new Blob([picture.data.slice()], { type: type === 'jpg' ? 'image/jpeg' : 'image/' + type })
}

export async function mediaPreview(file: Blob, kind: 'video' | 'audio', signal: AbortSignal, max: number) {
  signal.throwIfAborted()
  const formats =
    kind === 'audio' ? [MP3, FLAC, MP4, OGG, WAVE, ADTS, MATROSKA] : [MP4, QTFF, WEBM, MATROSKA, MPEG_TS, OGG]
  const input = new Input({ source: new BlobSource(file), formats })
  const dispose = () => input.dispose()
  signal.addEventListener('abort', dispose)
  const result: { image?: Blob | null; duration?: number; width?: number; height?: number } = {}
  try {
    result.duration = (await input.getDurationFromMetadata().catch(() => null)) ?? undefined
    if (kind === 'audio') {
      result.image = await audioCover(input)
    } else {
      // Use WebCodecs to seek to one frame without a blob: video CSP grant.
      const track = await input.getPrimaryVideoTrack()
      if (!track) return result
      result.width = await track.getDisplayWidth()
      result.height = await track.getDisplayHeight()
      const scale = Math.min(1, max / Math.max(result.width, result.height))
      const sink = new CanvasSink(track, {
        width: Math.max(1, Math.round(result.width * scale)),
        height: Math.max(1, Math.round(result.height * scale)),
        fit: 'contain',
      })
      const frame = await sink.getCanvas(await track.getFirstTimestamp())
      const canvas = frame?.canvas
      if (canvas instanceof HTMLCanvasElement) {
        result.image = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve))
      } else if (canvas) {
        result.image = await canvas.convertToBlob()
      }
    }
  } catch {
    // Missing art or unsupported codecs do not invalidate the original.
    signal.throwIfAborted()
  } finally {
    signal.removeEventListener('abort', dispose)
    dispose()
  }
  return result
}

export async function queuePreview(file: File, kind: 'video' | 'audio', signal: AbortSignal) {
  return (await mediaPreview(file, kind, signal, 128)).image
}
