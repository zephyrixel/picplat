use crate::{
    av,
    catalog::CatalogStore,
    config::AppConfig,
    model::{Blob, Kind},
    storage::{thumbnail_key, Storage},
};
use ab_glyph::{FontArc, PxScale};
use anyhow::Context;
use axum::body::Bytes;
use image::{imageops, DynamicImage, GenericImageView, Rgba};
use imageproc::drawing::draw_text_mut;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;
use tracing::warn;

#[derive(Clone)]
pub struct TranscodeQueue {
    db: Arc<Mutex<Connection>>,
    storage: Storage,
    config: Arc<AppConfig>,
    catalog: Arc<CatalogStore>,
    notify: Arc<Notify>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TranscodeStatus {
    pub status: String,
    pub attempts: u32,
}

#[derive(Debug)]
struct Job {
    id: i64,
    source_key: String,
    attempts: u32,
    max_attempts: u32,
}

impl TranscodeQueue {
    pub fn open(
        path: &str,
        storage: Storage,
        config: Arc<AppConfig>,
        catalog: Arc<CatalogStore>,
    ) -> anyhow::Result<Self> {
        if path != ":memory:" {
            if let Some(parent) = Path::new(path)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)?;
            }
        }
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS transcode_jobs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_key TEXT NOT NULL,
                kind TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                attempts INTEGER NOT NULL DEFAULT 0,
                max_attempts INTEGER NOT NULL,
                last_error TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE INDEX IF NOT EXISTS transcode_source_idx ON transcode_jobs(source_key,kind,id);
             CREATE INDEX IF NOT EXISTS transcode_pending_idx ON transcode_jobs(id) WHERE status='pending';
             CREATE UNIQUE INDEX IF NOT EXISTS transcode_pending_source_idx
                ON transcode_jobs(source_key, kind) WHERE status IN ('pending','running');
             UPDATE transcode_jobs SET status='pending' WHERE status='running';",
        )?;
        Ok(Self {
            db: Arc::new(Mutex::new(connection)),
            storage,
            config,
            catalog,
            notify: Arc::new(Notify::new()),
        })
    }

    pub fn forget(&self, source_key: &str) -> anyhow::Result<()> {
        self.db
            .lock()
            .map_err(|_| anyhow::anyhow!("queue lock poisoned"))?
            .execute(
                "DELETE FROM transcode_jobs WHERE source_key=?",
                [source_key],
            )?;
        Ok(())
    }

    pub fn enqueue_thumbnail(&self, blob: &Blob) -> anyhow::Result<()> {
        if !blob.can_thumbnail() {
            return Ok(());
        }
        self.record_thumbnail(&blob.key, "pending")?;
        self.notify.notify_one();
        Ok(())
    }

    // The upload receipt is also the local library entry. Use the bytes already
    // in memory and publish a URL only after the optional thumbnail is stored.
    pub async fn audio_thumbnail(&self, blob: &Blob, source: Bytes) -> anyhow::Result<()> {
        if self.status_for(&blob.key)?.is_some() {
            return Ok(());
        }
        let Some(image) = av::audio_cover(&blob.content_type, source).await? else {
            return Ok(());
        };
        let max = self.config.thumbnail_max_dimension;
        let bytes = tokio::task::spawn_blocking(move || encode_thumbnail(&image, max)).await??;
        self.store_thumbnail(&blob.key, bytes).await?;
        self.record_thumbnail(&blob.key, "succeeded")
    }

    fn record_thumbnail(&self, source_key: &str, status: &str) -> anyhow::Result<()> {
        let connection = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("transcode queue lock poisoned"))?;
        connection.execute(
            "INSERT INTO transcode_jobs(source_key,kind,max_attempts,status)
             VALUES(?1,'thumbnail',?2,?3)
             ON CONFLICT(source_key,kind) WHERE status IN ('pending','running') DO NOTHING",
            params![source_key, self.config.transcode_max_retries.max(1), status],
        )?;
        Ok(())
    }

    pub fn status_for(&self, key: &str) -> anyhow::Result<Option<TranscodeStatus>> {
        let db = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("transcode queue lock poisoned"))?;
        let mut statement = db.prepare_cached(
            "SELECT status,attempts FROM transcode_jobs
             WHERE source_key=? AND kind='thumbnail' ORDER BY id DESC LIMIT 1",
        )?;
        Ok(statement
            .query_row([key], |row| {
                Ok(TranscodeStatus {
                    status: row.get(0)?,
                    attempts: row.get(1)?,
                })
            })
            .optional()?)
    }

    pub fn statuses_for(&self, keys: &[&str]) -> anyhow::Result<HashMap<String, TranscodeStatus>> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        let connection = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("transcode queue lock poisoned"))?;
        // One indexed seek per distinct source in one snapshot, even for
        // pages containing multiple uploads of the same blob.
        let mut statement = connection.prepare_cached(
            "SELECT j.source_key,j.status,j.attempts
             FROM (SELECT DISTINCT value AS key FROM json_each(?)) k
             JOIN transcode_jobs j ON j.id=(
                SELECT id FROM transcode_jobs
                WHERE source_key=k.key AND kind='thumbnail' ORDER BY id DESC LIMIT 1
             )",
        )?;
        let jobs = statement
            .query_map([serde_json::to_string(keys)?], |row| {
                Ok((
                    row.get(0)?,
                    TranscodeStatus {
                        status: row.get(1)?,
                        attempts: row.get(2)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(jobs)
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            while self.process_one().await {
                // Drain all available work before sleeping.
            }
            self.notify.notified().await;
        }
    }

    async fn process_one(&self) -> bool {
        let Some(job) = self.claim_one() else {
            return false;
        };
        let result = self.process_job(&job).await;
        match result {
            Ok(()) => {
                self.finish(job.id, "succeeded", None, job.attempts);
            }
            Err(error) => {
                let attempts = job.attempts.saturating_add(1);
                let status = retry_status(attempts, job.max_attempts);
                warn!(job_id = job.id, source_key = %job.source_key, attempts, %error, "transcode job failed");
                self.finish(job.id, status, Some(error.to_string()), attempts);
            }
        }
        true
    }

    fn claim_one(&self) -> Option<Job> {
        let connection = self.db.lock().ok()?;
        let transaction = connection.unchecked_transaction().ok()?;
        let row: Option<(i64, String, i64, i64)> = transaction
            .query_row(
                "SELECT id,source_key,attempts,max_attempts FROM transcode_jobs
             WHERE status='pending' ORDER BY id LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .ok()?;
        let (id, source_key, attempts, max_attempts) = row?;
        transaction
            .execute(
                "UPDATE transcode_jobs SET status='running',updated_at=datetime('now') WHERE id=?1",
                params![id],
            )
            .ok()?;
        transaction.commit().ok()?;
        Some(Job {
            id,
            source_key,
            attempts: attempts.max(0) as u32,
            max_attempts: max_attempts.max(1) as u32,
        })
    }

    fn finish(&self, id: i64, status: &str, error: Option<String>, attempts: u32) {
        if let Ok(connection) = self.db.lock() {
            let _ = connection.execute(
                "UPDATE transcode_jobs SET status=?1,attempts=?2,last_error=?3,updated_at=datetime('now') WHERE id=?4",
                params![status, attempts, error, id],
            );
        }
    }

    async fn process_job(&self, job: &Job) -> anyhow::Result<()> {
        let _guard = self.catalog.writes.lock(job.source_key.clone()).await;
        let Some(blob) = self.catalog.source(&job.source_key)? else {
            return self.forget(&job.source_key);
        };
        let bytes = if blob.kind == Kind::Video {
            if !av::has_ffmpeg().await {
                return self.forget(&job.source_key);
            }
            let object = self
                .storage
                .read(&blob.key)
                .await
                .map_err(|_| anyhow::anyhow!("读取视频失败"))?;
            av::cover(
                object.body.into_async_read(),
                self.config.thumbnail_max_dimension,
            )
            .await?
        } else if blob.can_transform() {
            let source = self
                .storage
                .get_object(&blob.key)
                .await
                .map_err(|_| anyhow::anyhow!("读取原图失败"))?;
            let config = self.config.clone();
            tokio::task::spawn_blocking(move || {
                let image = image::load_from_memory(&source).context("原图不是可处理的图片")?;
                let image = if watermark_enabled(&config, true) {
                    apply_watermark(image, &config)?
                } else {
                    image
                };
                encode_thumbnail(&image, config.thumbnail_max_dimension).context("生成缩略图失败")
            })
            .await??
        } else {
            return self.forget(&job.source_key);
        };
        self.store_thumbnail(&job.source_key, bytes).await
    }

    async fn store_thumbnail(&self, source_key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        self.storage
            .put(&thumbnail_key(source_key), bytes, "image/webp", None)
            .await
            .map_err(|_| anyhow::anyhow!("写入缩略图失败"))?;
        Ok(())
    }
}

fn retry_status(attempts: u32, max_attempts: u32) -> &'static str {
    if attempts >= max_attempts.max(1) {
        "failed"
    } else {
        "pending"
    }
}

pub fn encode_thumbnail(image: &DynamicImage, max_dimension: u32) -> image::ImageResult<Vec<u8>> {
    let thumbnail = image.thumbnail(max_dimension, max_dimension);
    let mut output = std::io::Cursor::new(Vec::new());
    thumbnail.write_to(&mut output, image::ImageFormat::WebP)?;
    Ok(output.into_inner())
}

pub fn watermark_enabled(config: &AppConfig, variant: bool) -> bool {
    let scope = config.watermark_scope.as_str();
    (scope == "both" || (variant && scope == "variants") || (!variant && scope == "direct"))
        && (config.watermark_text.is_some() || config.watermark_image_path.is_some())
}

pub fn apply_watermark(
    mut image: DynamicImage,
    config: &AppConfig,
) -> anyhow::Result<DynamicImage> {
    if config.watermark_text.is_none() && config.watermark_image_path.is_none() {
        return Ok(image);
    }
    let (width, height) = image.dimensions();
    let margin = (width.min(height) / 50).max(4);
    if let Some(path) = &config.watermark_image_path {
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
            pixel.0[3] = ((pixel.0[3] as f32) * config.watermark_opacity) as u8;
        }
        let (x, y) = watermark_position(
            width,
            height,
            mark.width(),
            mark.height(),
            margin,
            &config.watermark_position,
        );
        let mut base = image.to_rgba8();
        imageops::overlay(&mut base, &mark, i64::from(x), i64::from(y));
        image = DynamicImage::ImageRgba8(base);
    }
    if let Some(text) = &config.watermark_text {
        let path = config
            .watermark_font_path
            .as_deref()
            .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        let font = FontArc::try_from_vec(
            fs::read(path).with_context(|| format!("读取水印字体失败: {path}"))?,
        )
        .map_err(|_| anyhow::anyhow!("水印字体无效"))?;
        let scale = PxScale::from(config.watermark_font_size as f32);
        let text_width = (text.chars().count() as u32 * config.watermark_font_size / 2).max(1);
        let text_height = config.watermark_font_size;
        let (x, y) = watermark_position(
            width,
            height,
            text_width,
            text_height,
            margin,
            &config.watermark_position,
        );
        let color = Rgba([255, 255, 255, (config.watermark_opacity * 255.0) as u8]);
        draw_text_mut(&mut image, color, x as i32, y as i32, scale, &font, text);
    }
    Ok(image)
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
        let mut config =
            crate::config::AppConfig::test_defaults(std::path::PathBuf::from(":memory:"));
        config.watermark_scope = "both".into();
        config.watermark_text = Some("PICPLAT".into());
        let image = DynamicImage::new_rgba8(120, 80);
        let output =
            apply_watermark(image, &config).expect("watermark should render with system font");
        assert_eq!(output.dimensions(), (120, 80));
        assert!(output
            .to_rgba8()
            .pixels()
            .any(|pixel| pixel.0 != [0, 0, 0, 0]));
    }

    #[test]
    fn watermark_scope_defaults_off() {
        let config = crate::config::AppConfig::test_defaults(std::path::PathBuf::from(":memory:"));
        assert!(!watermark_enabled(&config, false));
    }

    #[test]
    fn transcode_jobs_retry_until_the_configured_limit() {
        assert_eq!(retry_status(1, 3), "pending");
        assert_eq!(retry_status(2, 3), "pending");
        assert_eq!(retry_status(3, 3), "failed");
        assert_eq!(retry_status(1, 0), "failed");
    }

    #[test]
    fn thumbnail_dimensions_and_encoding_are_bounded() {
        let source = DynamicImage::new_rgb8(16, 8);
        let bytes = encode_thumbnail(&source, 4).unwrap();
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().dimensions(),
            (4, 2)
        );
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::WebP
        );
        assert_eq!(
            thumbnail_key("_blobs/abc.png"),
            "_thumbs/_blobs/abc.png.webp"
        );
    }
}
