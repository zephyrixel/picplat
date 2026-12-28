import { BlobSource, CanvasSink, Input, MATROSKA, MP4, MPEG_TS, OGG, QTFF, WEBM } from 'mediabunny'

// The app CSP permits blob: images but not blob: video. Decode one frame from
// the local file with WebCodecs, without uploading or reading the whole file.
export async function videoFrame(file: File, signal: AbortSignal) {
  signal.throwIfAborted()
  const input = new Input({ source: new BlobSource(file), formats: [MP4, QTFF, WEBM, MATROSKA, MPEG_TS, OGG] })
  const dispose = () => input.dispose()
  signal.addEventListener('abort', dispose)
  try {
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
