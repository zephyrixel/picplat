//! Optional metadata and posters. Detection, limits and blob identity never
//! depend on external programs being installed or on a codec being available.
use crate::model::{Blob, Kind};
use anyhow::{ensure, Context, Result};
use axum::body::Bytes;
use image::{DynamicImage, ImageFormat};
use lofty::{config::ParseOptions, file::TaggedFileExt, picture::PictureType, probe::Probe};
use std::{io::Cursor, path::Path, process::Stdio, time::Duration};
use tempfile::TempPath;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

// A seekable input also works for MP4 files with the index at the end. Use a
// private random name, never a user-provided filename or URL.
async fn input_file(mut source: impl AsyncRead + Unpin) -> Result<TempPath> {
    let (file, path) = tempfile::NamedTempFile::new()?.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    tokio::io::copy(&mut source, &mut file).await?;
    file.flush().await?;
    Ok(path)
}

fn command(program: &str, path: &Path) -> Command {
    media_command(program, path, "file")
}

fn media_command(program: &str, path: &Path, protocols: &str) -> Command {
    let mut command = Command::new(program);
    command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        // Restrict demuxers to media, excluding playlists and network protocols.
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            protocols,
            "-format_whitelist",
            "mov,matroska,ogg,avi,asf,flv,mpegts,mpegvideo,mpeg,mp3,wav,flac,aac,aiff",
            "-threads",
            "1",
            "-max_alloc",
            "134217728",
            "-i",
        ])
        .arg(path);
    command
}

pub async fn probe(blob: &mut Blob, bytes: &[u8]) -> Result<()> {
    let path = input_file(bytes).await?;
    let mut cmd = command("ffprobe", &path);
    let stream = if blob.kind == Kind::Video {
        "V:0"
    } else {
        "a:0"
    };
    cmd.args([
        "-select_streams",
        stream,
        "-show_entries",
        "format=duration:stream=width,height,duration",
        "-of",
        "json",
    ]);
    let output = timeout(Duration::from_secs(10), cmd.output()).await??;
    ensure!(output.status.success(), "ffprobe could not read media");
    let data: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let track = &data["streams"][0];
    let duration = |value: &serde_json::Value| {
        value
            .as_str()?
            .parse::<f64>()
            .ok()
            .filter(|d| d.is_finite() && *d >= 0.0)
    };
    blob.duration = duration(&data["format"]["duration"]).or_else(|| duration(&track["duration"]));
    if blob.kind == Kind::Video {
        let dimension = |name: &str| u32::try_from(track[name].as_u64()?).ok().filter(|n| *n > 0);
        blob.width = dimension("width");
        blob.height = dimension("height");
    }
    Ok(())
}

pub async fn has_ffmpeg() -> bool {
    static AVAILABLE: tokio::sync::OnceCell<bool> = tokio::sync::OnceCell::const_new();
    *AVAILABLE.get_or_init(|| async {
        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-version").kill_on_drop(true);
        matches!(timeout(Duration::from_secs(5), cmd.output()).await, Ok(Ok(out)) if out.status.success())
    }).await
}

// Only the server-generated signed object URL is accepted here. FFmpeg can
// seek over HTTP (including a trailing moov) without staging the entire file.
pub async fn cover(url: &str, max: u32) -> Result<Vec<u8>> {
    let mut cmd = media_command("ffmpeg", Path::new(url), "http,https,tcp,tls");
    cmd.args([
        "-map",
        "0:V:0",
        "-frames:v",
        "1",
        "-vf",
        &format!("scale={max}:{max}:force_original_aspect_ratio=decrease"),
        "-c:v",
        "libwebp",
        "-f",
        "webp",
        "pipe:1",
    ]);
    let output = timeout(Duration::from_secs(30), cmd.output()).await??;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "no video frame"
    );
    Ok(output.stdout)
}

const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

pub async fn audio_cover(mime: &str, source: Bytes) -> Result<Option<DynamicImage>> {
    if mime == "audio/x-ms-wma" {
        let data = wma_picture(&source).await?;
        return Ok(tokio::task::spawn_blocking(move || decode_cover(&data)).await?);
    }
    Ok(tokio::task::spawn_blocking(move || embedded_cover(&source)).await?)
}

fn decode_cover(data: &[u8]) -> Option<DynamicImage> {
    if data.len() > MAX_COVER_BYTES {
        return None;
    }
    // Neither a tag's MIME nor its declared dimensions are authoritative.
    let format = image::guess_format(data).ok()?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return None;
    }
    crate::format::decode(data, format, 4096, 64 * 1024 * 1024).ok()
}

fn embedded_cover(source: &[u8]) -> Option<DynamicImage> {
    let file = Probe::new(Cursor::new(source))
        .options(ParseOptions::new().read_properties(false))
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let picture = file
        .tags()
        .iter()
        .flat_map(|tag| tag.pictures())
        .min_by_key(|p| p.pic_type() != PictureType::CoverFront)?;
    decode_cover(picture.data())
}

// Lofty doesn't support ASF. Copy only an attached picture, without letting
// FFmpeg render it. Apply the same byte and decoder limits as for other tags.
async fn wma_picture(source: &[u8]) -> Result<Vec<u8>> {
    let path = input_file(source).await?;
    let mut cmd = command("ffmpeg", &path);
    cmd.args([
        "-map",
        "0:v:0",
        "-map",
        "-0:V?",
        "-frames:v",
        "1",
        "-c:v",
        "copy",
        "-f",
        "image2pipe",
        "pipe:1",
    ])
    .stdout(Stdio::piped());
    let mut child = cmd.spawn()?;
    let mut data = Vec::new();
    let mut output = child
        .stdout
        .take()
        .context("missing ffmpeg output")?
        .take(MAX_COVER_BYTES as u64 + 1);
    timeout(Duration::from_secs(10), async {
        output.read_to_end(&mut data).await?;
        ensure!(data.len() <= MAX_COVER_BYTES, "oversized WMA artwork");
        if !child.wait().await?.success() {
            data.clear();
        }
        Ok(data)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    // FFmpeg silence with a 96x64 testsrc image. MP3 has a JPEG APIC, the
    // remaining files have PNG art in PICTURE, covr or METADATA_BLOCK_PICTURE.
    #[test]
    fn embedded_covers_decode_across_audio_containers() {
        for (name, source) in [
            ("mp3", &include_bytes!("testdata/covered.mp3")[..]),
            ("flac", &include_bytes!("testdata/covered.flac")[..]),
            ("m4a", &include_bytes!("testdata/covered.m4a")[..]),
            ("ogg", &include_bytes!("testdata/covered.ogg")[..]),
            ("opus", &include_bytes!("testdata/covered.opus")[..]),
        ] {
            assert_eq!(
                crate::format::sniff(source).unwrap().kind,
                Kind::Audio,
                "{name}"
            );
            let image = embedded_cover(source).expect(name);
            assert_eq!((image.width(), image.height()), (96, 64), "{name}");
        }
    }

    #[test]
    fn missing_or_invalid_art_is_optional() {
        assert!(embedded_cover(include_bytes!("testdata/silence.wav")).is_none());
        assert!(embedded_cover(b"ID3").is_none());
        assert!(decode_cover(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none());
        assert!(decode_cover(b"\x89PNG\r\n\x1a\ntruncated").is_none());
    }

    #[test]
    fn covers_must_fit_both_encoded_and_decoded_limits() {
        for (w, h, accepted) in [(4096, 1, true), (4097, 1, false), (1, 4097, false)] {
            let mut data = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(w, h)
                .write_to(&mut data, ImageFormat::Png)
                .unwrap();
            assert_eq!(decode_cover(data.get_ref()).is_some(), accepted);
        }
        let mut data = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(16, 16)
            .write_to(&mut data, ImageFormat::WebP)
            .unwrap();
        let mut data = data.into_inner();
        assert!(decode_cover(&data).is_some());
        data.resize(MAX_COVER_BYTES + 1, 0);
        assert!(decode_cover(&data).is_none());
    }

    #[test]
    fn id3_prefers_front_and_checks_bytes_even_when_tag_claims_jpeg() {
        use lofty::{
            config::WriteOptions,
            picture::{MimeType, Picture},
            tag::{Tag, TagExt, TagType},
        };

        let mut file = Cursor::new(include_bytes!("testdata/covered.mp3").to_vec());
        let mut tag = Tag::new(TagType::Id3v2);
        for (kind, width) in [(PictureType::CoverBack, 2), (PictureType::CoverFront, 3)] {
            let mut data = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(width, 1)
                .write_to(&mut data, ImageFormat::Png)
                .unwrap();
            tag.push_picture(
                Picture::unchecked(data.into_inner())
                    .pic_type(kind)
                    .mime_type(MimeType::Png)
                    .build(),
            );
        }
        tag.save_to(&mut file, WriteOptions::default()).unwrap();
        assert_eq!(embedded_cover(file.get_ref()).unwrap().width(), 3);

        let mut tag = Tag::new(TagType::Id3v2);
        tag.push_picture(
            Picture::unchecked(b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec())
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Jpeg)
                .build(),
        );
        file.set_position(0);
        tag.save_to(&mut file, WriteOptions::default()).unwrap();
        assert_eq!(
            crate::format::sniff(file.get_ref()).unwrap().kind,
            Kind::Audio
        );
        assert!(embedded_cover(file.get_ref()).is_none());
    }
}
