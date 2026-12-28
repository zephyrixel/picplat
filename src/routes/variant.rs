use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
    storage::variant_prefix,
    transcode,
};
use axum::http::StatusCode;
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageEncoder};
use serde::Deserialize;
use std::io::Cursor;
#[derive(Debug, Default, Deserialize)]
pub struct VariantQuery {
    #[serde(alias = "width", alias = "max_width")]
    pub w: Option<String>,
    #[serde(alias = "height", alias = "max_height")]
    pub h: Option<String>,
    #[serde(alias = "quality")]
    pub q: Option<String>,
    #[serde(alias = "format")]
    pub f: Option<String>,
    pub thumbnail: Option<String>,
    pub download: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VariantFormat {
    Webp,
    Jpeg,
    Png,
}

impl VariantFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    pub(super) fn content_type(self) -> &'static str {
        match self {
            Self::Webp => "image/webp",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct VariantSpec {
    width: Option<u32>,
    height: Option<u32>,
    quality: u8,
    pub(super) format: VariantFormat,
}

const DEFAULT_VARIANT_QUALITY: u8 = 82;
const MAX_VARIANT_DIMENSION: u32 = 4096;
const MAX_VARIANT_PIXELS: u64 = 16_777_216;

impl VariantQuery {
    pub(super) fn to_spec(&self, default_when_empty: bool) -> ApiResult<Option<VariantSpec>> {
        let has_parameters =
            self.w.is_some() || self.h.is_some() || self.q.is_some() || self.f.is_some();
        if !has_parameters && !default_when_empty {
            return Ok(None);
        }
        let width = parse_variant_dimension(self.w.as_deref(), "w")?;
        let height = parse_variant_dimension(self.h.as_deref(), "h")?;
        if let (Some(width), Some(height)) = (width, height) {
            if u64::from(width) * u64::from(height) > MAX_VARIANT_PIXELS {
                return Err(api_error(StatusCode::BAD_REQUEST, "变体尺寸过大"));
            }
        }
        let quality = self
            .q
            .as_deref()
            .map(|value| {
                value
                    .parse::<u8>()
                    .ok()
                    .filter(|value| (1..=100).contains(value))
                    .ok_or_else(|| {
                        api_error(StatusCode::BAD_REQUEST, "质量 q 必须是 1 到 100 之间的整数")
                    })
            })
            .transpose()?
            .unwrap_or(DEFAULT_VARIANT_QUALITY);
        let format = match self
            .f
            .as_deref()
            .unwrap_or("webp")
            .to_ascii_lowercase()
            .as_str()
        {
            "webp" => VariantFormat::Webp,
            "jpg" | "jpeg" => VariantFormat::Jpeg,
            "png" => VariantFormat::Png,
            _ => {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "格式 f 只支持 webp、jpeg 或 png",
                ))
            }
        };
        Ok(Some(VariantSpec {
            width,
            height,
            quality,
            format,
        }))
    }
}

fn parse_variant_dimension(value: Option<&str>, name: &str) -> ApiResult<Option<u32>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let parsed = value
        .parse::<u32>()
        .ok()
        .filter(|value| (1..=MAX_VARIANT_DIMENSION).contains(value));
    parsed.map(Some).ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            format!("尺寸 {name} 必须是 1 到 {MAX_VARIANT_DIMENSION} 之间的整数"),
        )
    })
}

pub(super) fn variant_key(key: &str, spec: VariantSpec) -> String {
    format!(
        "{}{}x{}-q{}.{ext}",
        variant_prefix(key),
        spec.width.unwrap_or(0),
        spec.height.unwrap_or(0),
        spec.quality,
        ext = spec.format.extension()
    )
}

pub(crate) fn encode_variant_with_watermark(
    source: &[u8],
    spec: VariantSpec,
    config: &AppConfig,
) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(source).map_err(|_| "原图不是有效图片".to_owned())?;
    let image = resize_variant(image, spec.width, spec.height);
    let image = if transcode::watermark_enabled(config, true) {
        transcode::apply_watermark(image, config).map_err(|error| error.to_string())?
    } else {
        image
    };
    encode_dynamic_variant(image, spec)
}

fn encode_dynamic_variant(image: DynamicImage, spec: VariantSpec) -> Result<Vec<u8>, String> {
    let (width, height) = image.dimensions();
    let mut output = Cursor::new(Vec::new());
    match spec.format {
        VariantFormat::Webp => {
            let rgba = image.to_rgba8();
            let mut encoder = image_webp::WebPEncoder::new(&mut output);
            let mut params = image_webp::EncoderParams::default();
            params.use_lossy = true;
            params.lossy_quality = spec.quality;
            encoder.set_params(params);
            encoder
                .encode(rgba.as_raw(), width, height, image_webp::ColorType::Rgba8)
                .map_err(|error| format!("WebP 编码失败: {error}"))?;
        }
        VariantFormat::Jpeg => {
            let rgb = image.to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, spec.quality)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|error| format!("JPEG 编码失败: {error}"))?;
        }
        VariantFormat::Png => {
            let rgba = image.to_rgba8();
            image::codecs::png::PngEncoder::new_with_quality(
                &mut output,
                image::codecs::png::CompressionType::Default,
                image::codecs::png::FilterType::Adaptive,
            )
            .write_image(rgba.as_raw(), width, height, ExtendedColorType::Rgba8)
            .map_err(|error| format!("PNG 编码失败: {error}"))?;
        }
    }
    Ok(output.into_inner())
}

fn resize_variant(image: DynamicImage, width: Option<u32>, height: Option<u32>) -> DynamicImage {
    let (source_width, source_height) = image.dimensions();
    let max_width = width.unwrap_or(source_width).min(source_width);
    let max_height = height.unwrap_or(source_height).min(source_height);
    let scale = (f64::from(max_width) / f64::from(source_width))
        .min(f64::from(max_height) / f64::from(source_height))
        .min(1.0);
    if scale >= 1.0 {
        return image;
    }
    let target_width = (f64::from(source_width) * scale).round().max(1.0) as u32;
    let target_height = (f64::from(source_height) * scale).round().max(1.0) as u32;
    image.resize(
        target_width,
        target_height,
        image::imageops::FilterType::Lanczos3,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;
    #[test]
    fn variant_parameters_are_bounded_and_default_to_webp() {
        let query = VariantQuery {
            w: Some("1200".into()),
            h: Some("900".into()),
            q: Some("80".into()),
            ..Default::default()
        };
        let spec = query.to_spec(false).unwrap().unwrap();
        assert_eq!(spec.format, VariantFormat::Webp);
        assert_eq!(spec.quality, 80);
        assert!(VariantQuery {
            w: Some("4097".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_err());
        assert!(VariantQuery {
            w: Some("4096".into()),
            h: Some("4096".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_ok());
        assert!(VariantQuery {
            w: Some("4096".into()),
            h: Some("4095".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_ok());
        assert!(VariantQuery {
            f: Some("avif".into()),
            ..Default::default()
        }
        .to_spec(false)
        .is_err());
    }

    #[test]
    fn variants_resize_without_upscaling_and_encode_webp() {
        let source = DynamicImage::new_rgb8(800, 400);
        let mut source_bytes = Cursor::new(Vec::new());
        source
            .write_to(&mut source_bytes, ImageFormat::Png)
            .expect("source should encode");
        let bytes = encode_variant_with_watermark(
            source_bytes.get_ref(),
            VariantSpec {
                width: Some(120),
                height: Some(120),
                quality: 80,
                format: VariantFormat::Webp,
            },
            &AppConfig::test_defaults(":memory:".into()),
        )
        .expect("variant should encode");
        let decoded = image::load_from_memory(&bytes).expect("variant should decode");
        assert_eq!(decoded.dimensions(), (120, 60));
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::WebP);
        let unchanged = resize_variant(source.clone(), Some(1200), Some(1200));
        assert_eq!(unchanged.dimensions(), (800, 400));
    }
}
