//! Optional metadata and posters. Detection, limits and blob identity never
//! depend on these programs being installed or on a codec being available.
use crate::model::{Blob, Kind};
use anyhow::{ensure, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tempfile::TempPath;
use tokio::{
    io::{AsyncRead, AsyncWriteExt},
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
            "file",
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

pub async fn cover(source: impl AsyncRead + Unpin, max: u32) -> Result<Vec<u8>> {
    let path = input_file(source).await?;
    let mut cmd = command("ffmpeg", &path);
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
