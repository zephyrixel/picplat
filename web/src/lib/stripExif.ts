// Keep slices of the original Blob, including compressed pixels, animation,
// ICC and XMP. Only read the window containing the next segment header.
export async function stripExif(file: Blob, mime: string, signal: AbortSignal): Promise<Blob> {
  if (!['image/jpeg', 'image/png', 'image/webp'].includes(mime)) return file
  let start = 0
  let bytes = new Uint8Array(0)
  async function header(offset: number, length: number) {
    signal.throwIfAborted()
    if (offset + length > file.size) throw new RangeError('Truncated image header')
    if (offset < start || offset + length > start + bytes.length) {
      start = offset
      bytes = new Uint8Array(await file.slice(offset, offset + 65536).arrayBuffer())
    }
    return new DataView(bytes.buffer, offset - start, length)
  }

  const kept: BlobPart[] = []
  let cursor = 0
  function remove(from: number, to: number) {
    if (to > file.size) throw new RangeError('Truncated image segment')
    kept.push(file.slice(cursor, from))
    cursor = to
  }

  if (mime === 'image/jpeg') {
    let pos = 2
    while (pos < file.size) {
      const marker = await header(pos, 2)
      const id = marker.getUint8(1)
      if (marker.getUint8(0) !== 0xff || id === 0xda || id === 0xd9) break
      if (id === 0xff) {
        pos++
        continue
      }
      if (id === 1 || (id >= 0xd0 && id <= 0xd7)) {
        pos += 2
        continue
      }
      const length = (await header(pos + 2, 2)).getUint16(0)
      if (length < 2) throw new RangeError('Invalid JPEG segment')
      const end = pos + 2 + length
      if (id === 0xe1 && length >= 8) {
        const tag = await header(pos + 4, 6)
        if (tag.getUint32(0) === 0x45786966 && tag.getUint16(4) === 0) remove(pos, end) // Exif\0\0
      }
      pos = end
    }
  } else if (mime === 'image/png') {
    let pos = 8
    while (pos < file.size) {
      const chunk = await header(pos, 8)
      const end = pos + chunk.getUint32(0) + 12
      if (chunk.getUint32(4) === 0x65584966) remove(pos, end) // eXIf, including its CRC
      if (chunk.getUint32(4) === 0x49454e44) break // IEND
      pos = end
    }
  } else {
    let pos = 12
    let flags: number | undefined
    let removed = 0
    const riffSize = (await header(4, 4)).getUint32(0, true)
    while (pos < riffSize + 8) {
      const chunk = await header(pos, 8)
      const size = chunk.getUint32(4, true)
      const end = pos + 8 + size + (size % 2)
      if (chunk.getUint32(0) === 0x56503858) flags = pos + 8 // VP8X
      if (chunk.getUint32(0) === 0x45584946) {
        remove(pos, end) // EXIF, including RIFF padding
        removed += end - pos
      }
      pos = end
    }
    if (!removed) return file
    const length = new DataView(new ArrayBuffer(4))
    length.setUint32(0, riffSize - removed, true)
    const result = new Blob([...kept, file.slice(cursor)])
    const prefix: BlobPart[] = [result.slice(0, 4), length]
    if (flags !== undefined) {
      const flag = (await header(flags, 1)).getUint8(0) & ~0x08
      prefix.push(result.slice(8, flags), new Uint8Array([flag]), result.slice(flags + 1))
    } else {
      prefix.push(result.slice(8))
    }
    return new Blob(prefix, { type: mime })
  }
  return cursor ? new Blob([...kept, file.slice(cursor)], { type: mime }) : file
}
