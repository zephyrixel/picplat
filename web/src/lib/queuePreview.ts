import { imageSize } from 'image-size'
import { ADTS, BlobSource, CanvasSink, FLAC, Input, MATROSKA, MP3, MP4, MPEG_TS, OGG, QTFF, WAVE, WEBM } from 'mediabunny'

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

export async function queuePreview(file: File, kind: 'video' | 'audio', signal: AbortSignal) {
  signal.throwIfAborted()
  const formats = kind === 'audio'
    ? [MP3, FLAC, MP4, OGG, WAVE, ADTS, MATROSKA]
    : [MP4, QTFF, WEBM, MATROSKA, MPEG_TS, OGG]
  const input = new Input({ source: new BlobSource(file), formats })
  const dispose = () => input.dispose()
  signal.addEventListener('abort', dispose)
  try {
    if (kind === 'audio') return await audioCover(input)
    // The app CSP permits blob: images but not blob: video. Decode one frame with WebCodecs.
    const track = await input.getPrimaryVideoTrack()
    if (!track) return
    const sink = new CanvasSink(track, { width: 128, height: 96, fit: 'cover' })
    const frame = await sink.getCanvas(await track.getFirstTimestamp())
    if (!frame || !(frame.canvas instanceof HTMLCanvasElement)) return
    const canvas = frame.canvas
    return new Promise<Blob | null>((resolve) => canvas.toBlob(resolve))
  } finally {
    signal.removeEventListener('abort', dispose)
    dispose()
  }
}
