//! The same allowlist governs uploads and inline delivery. Neither the filename
//! nor a client- or storage-supplied Content-Type participates in detection.
use crate::model::Kind;
use file_format::FileFormat;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::io::Cursor;

pub const SVG: &str = "image/svg+xml";

pub struct Format {
    pub kind: Kind,
    pub mime: String,
    pub extension: String,
}

pub fn kind_for(mime: &str) -> Option<Kind> {
    Some(match mime {
        "image/png"
        | "image/jpeg"
        | "image/gif"
        | "image/webp"
        | "image/avif"
        | "image/bmp"
        | "image/tiff"
        | "image/vnd.microsoft.icon"
        | SVG => Kind::Image,
        "video/mp4" | "video/quicktime" | "video/webm" | "video/ogg" | "video/matroska"
        | "video/x-msvideo" | "video/x-ms-wmv" | "video/x-flv" | "video/3gpp" | "video/3gpp2"
        | "video/mp2t" | "video/mpeg" => Kind::Video,
        "audio/mpeg" | "audio/ogg" | "audio/wav" | "audio/flac" | "audio/mp4" | "audio/aac"
        | "audio/x-ms-wma" | "audio/x-aiff" | "audio/midi" | "audio/matroska" => Kind::Audio,
        _ => return None,
    })
}

// AVIF decoding requires a separate native decoder. Keep it and SVG as originals.
pub fn decoder(mime: &str) -> Option<ImageFormat> {
    ImageFormat::from_mime_type(mime).filter(|f| *f != ImageFormat::Avif && f.reading_enabled())
}

pub fn decode(
    bytes: &[u8],
    format: ImageFormat,
    max_side: u32,
    max_alloc: u64,
) -> image::ImageResult<DynamicImage> {
    decode_reader(Cursor::new(bytes), format, max_side, max_alloc)
}

pub fn decode_reader(
    input: impl std::io::BufRead + std::io::Seek,
    format: ImageFormat,
    max_side: u32,
    max_alloc: u64,
) -> image::ImageResult<DynamicImage> {
    let mut reader = ImageReader::with_format(input, format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_alloc);
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    reader.limits(limits);
    reader.decode()
}

pub fn sniff(bytes: &[u8]) -> Option<Format> {
    let prefix = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    let format = if prefix.starts_with(b"<") {
        // Require a well-formed SVG document, not an HTML/XML wrapper containing an SVG.
        let xml = std::str::from_utf8(prefix).ok()?;
        let doc = roxmltree::Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                nodes_limit: 200_000,
                ..Default::default()
            },
        )
        .ok()?;
        let tag = doc.root_element().tag_name();
        if tag.name() != "svg"
            || tag
                .namespace()
                .is_some_and(|ns| ns != "http://www.w3.org/2000/svg")
        {
            return None;
        }
        FileFormat::ScalableVectorGraphics
    } else {
        FileFormat::from_bytes(bytes)
    };
    // Normalize container MIME aliases for browsers. The deep readers distinguish
    // audio/video tracks in MP4, Matroska and ASF, and skip ID3 tags.
    let mime = match format {
        FileFormat::AnimatedPortableNetworkGraphics => "image/png",
        FileFormat::Av1ImageFileFormatSequence => "image/avif",
        FileFormat::AppleItunesVideo => "video/mp4",
        FileFormat::AppleItunesAudio => "audio/mp4",
        FileFormat::WaveformAudio => "audio/wav",
        FileFormat::OggOpus => "audio/ogg",
        _ => format.media_type(),
    };
    Some(Format {
        kind: kind_for(mime)?,
        mime: mime.to_owned(),
        extension: format.extension().to_owned(),
    })
}
