//! Shared image processing for original delivery, variants and thumbnails.
use ab_glyph::{FontArc, PxScale};
use anyhow::Context;
use image::{imageops, DynamicImage, GenericImageView, Rgba};
use imageproc::drawing::draw_text_mut;
use std::fs;

#[derive(Clone)]
pub struct Watermark {
    pub scope: String,
    pub text: Option<String>,
    pub image_path: Option<String>,
    pub position: String,
    pub opacity: f32,
    pub font_size: u32,
    pub font_path: Option<String>,
}

impl Watermark {
    fn enabled(&self, scope: &str) -> bool {
        (self.scope == "both" || self.scope == scope)
            && (self.text.is_some() || self.image_path.is_some())
    }

    // Decide before fetching bytes so unchanged originals can use Range.
    pub fn direct_enabled(&self) -> bool {
        self.enabled("direct")
    }

    pub fn variants_enabled(&self) -> bool {
        self.enabled("variants")
    }

    pub fn apply_variant(&self, image: DynamicImage) -> anyhow::Result<DynamicImage> {
        if self.variants_enabled() {
            self.apply(image)
        } else {
            Ok(image)
        }
    }

    pub fn apply(&self, mut image: DynamicImage) -> anyhow::Result<DynamicImage> {
        let (width, height) = image.dimensions();
        let margin = (width.min(height) / 50).max(4);
        if let Some(path) = &self.image_path {
            let mut mark = image::open(path)
                .with_context(|| format!("读取水印图片失败: {path}"))?
                .to_rgba8();
            let target = (width.min(height) / 4).max(32);
            let scale = (target as f32 / mark.width().max(mark.height()) as f32).min(1.0);
            if scale < 1.0 {
                mark = imageops::resize(
                    &mark,
                    (mark.width() as f32 * scale) as u32,
                    (mark.height() as f32 * scale) as u32,
                    imageops::FilterType::Lanczos3,
                );
            }
            for pixel in mark.pixels_mut() {
                pixel.0[3] = ((pixel.0[3] as f32) * self.opacity) as u8;
            }
            let (x, y) = watermark_position(
                width,
                height,
                mark.width(),
                mark.height(),
                margin,
                &self.position,
            );
            let mut base = image.to_rgba8();
            imageops::overlay(&mut base, &mark, i64::from(x), i64::from(y));
            image = DynamicImage::ImageRgba8(base);
        }
        if let Some(text) = &self.text {
            let path = self
                .font_path
                .as_deref()
                .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
            let font = FontArc::try_from_vec(
                fs::read(path).with_context(|| format!("读取水印字体失败: {path}"))?,
            )
            .map_err(|_| anyhow::anyhow!("水印字体无效"))?;
            let scale = PxScale::from(self.font_size as f32);
            let text_width = (text.chars().count() as u32 * self.font_size / 2).max(1);
            let text_height = self.font_size;
            let (x, y) = watermark_position(
                width,
                height,
                text_width,
                text_height,
                margin,
                &self.position,
            );
            let color = Rgba([255, 255, 255, (self.opacity * 255.0) as u8]);
            draw_text_mut(&mut image, color, x as i32, y as i32, scale, &font, text);
        }
        Ok(image)
    }
}

fn watermark_position(
    width: u32,
    height: u32,
    mark_width: u32,
    mark_height: u32,
    margin: u32,
    position: &str,
) -> (u32, u32) {
    let x = match position {
        "top-left" | "bottom-left" => margin,
        "top-center" | "center" | "bottom-center" => width.saturating_sub(mark_width) / 2,
        _ => width.saturating_sub(mark_width).saturating_sub(margin),
    };
    let y = match position {
        "top-left" | "top-center" | "top-right" => margin,
        "center" => height.saturating_sub(mark_height) / 2,
        _ => height.saturating_sub(mark_height).saturating_sub(margin),
    };
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watermark_changes_pixels_without_changing_dimensions() {
        let mut config = crate::config::AppConfig::test_defaults();
        config.watermark.scope = "both".into();
        config.watermark.text = Some("PICPLAT".into());
        let image = DynamicImage::new_rgba8(120, 80);
        let output = config
            .watermark
            .apply_variant(image)
            .expect("watermark should render with system font");
        assert_eq!(output.dimensions(), (120, 80));
        assert!(output
            .to_rgba8()
            .pixels()
            .any(|pixel| pixel.0 != [0, 0, 0, 0]));
    }

    #[test]
    fn watermark_scope_defaults_off() {
        let config = crate::config::AppConfig::test_defaults();
        assert!(!config.watermark.direct_enabled());
    }

    #[test]
    fn variant_only_settings_leave_originals_unchanged() {
        let mut mark = crate::config::AppConfig::test_defaults().watermark;
        mark.scope = "both".into();
        assert!(!mark.direct_enabled());
        mark.image_path = Some("missing-watermark".into());
        assert!(mark.direct_enabled());
        mark.scope = "variants".into();
        assert!(!mark.direct_enabled());
        assert!(mark.apply_variant(DynamicImage::new_rgba8(2, 2)).is_err());
        mark.scope = "direct".into();
        assert!(mark.apply_variant(DynamicImage::new_rgba8(2, 2)).is_ok());
    }
}
