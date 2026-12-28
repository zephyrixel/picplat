use crate::{
    av,
    catalog::{CatalogStore, JobStore, TranscodeJob, TranscodeStatus},
    config::AppConfig,
    format,
    keys::{preview_key, thumbnail_key, DIRECT_PREFIX},
    model::{digest, Blob, Kind},
    storage::Storage,
};
use anyhow::Context;
use axum::body::Bytes;
use image::DynamicImage;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Notify;
use tracing::warn;

pub struct TranscodeQueue {
    jobs: JobStore,
    config: Arc<AppConfig>,
    storage: Storage,
    catalog: Arc<CatalogStore>,
    notify: Notify,
}

impl TranscodeQueue {
    pub fn new(
        jobs: JobStore,
        storage: Storage,
        catalog: Arc<CatalogStore>,
        config: Arc<AppConfig>,
    ) -> Self {
        Self {
            jobs,
            config,
            storage,
            catalog,
            notify: Notify::new(),
        }
    }

    pub fn forget(&self, source_key: &str) -> anyhow::Result<()> {
        self.jobs.forget(source_key)
    }

    pub fn enqueue_thumbnail(&self, blob: &Blob) -> anyhow::Result<()> {
        if !blob.can_thumbnail() || blob.preview_hash.is_some() {
            return Ok(());
        }
        if !self.catalog.mark_preview_pending(&blob.key)? {
            return Ok(());
        }
        if let Err(error) = self
            .jobs
            .enqueue(&blob.key, self.config.transcode_max_retries)
        {
            let _ = self.catalog.mark_preview_missing(&blob.key);
            return Err(error);
        }
        self.notify.notify_one();
        Ok(())
    }

    // The upload receipt is also the local library entry. Use the bytes already
    // in memory and publish a URL only after the optional thumbnail is stored.
    pub async fn audio_thumbnail(&self, blob: &Blob, source: Bytes) -> anyhow::Result<()> {
        if blob.preview_hash.is_some() || !self.catalog.mark_preview_pending(&blob.key)? {
            return Ok(());
        }
        let image = match av::audio_cover(&blob.content_type, source).await {
            Ok(Some(image)) => image,
            Ok(None) => {
                self.catalog.mark_preview_failed(&blob.key)?;
                return Ok(());
            }
            Err(error) => {
                let _ = self.catalog.mark_preview_missing(&blob.key);
                return Err(error);
            }
        };
        let max = self.config.thumbnail_max_dimension;
        let bytes = tokio::task::spawn_blocking(move || encode_thumbnail(&image, max)).await??;
        if let Err(error) = self.store_thumbnail(&blob.key, bytes).await {
            let _ = self.catalog.mark_preview_missing(&blob.key);
            return Err(error);
        }
        self.jobs
            .record_ready(&blob.key, self.config.transcode_max_retries)
    }

    pub fn status_for(&self, key: &str) -> anyhow::Result<Option<TranscodeStatus>> {
        self.jobs.status_for(key)
    }

    pub fn statuses_for(&self, keys: &[&str]) -> anyhow::Result<HashMap<String, TranscodeStatus>> {
        self.jobs.statuses_for(keys)
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            match self.process_one().await {
                Ok(true) => continue,
                Ok(false) => self.notify.notified().await,
                Err(error) => {
                    warn!(%error, "transcode queue unavailable");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn process_one(&self) -> anyhow::Result<bool> {
        let Some(job) = self.jobs.claim()? else {
            return Ok(false);
        };
        let failure = self.process_job(&job).await.err().map(|error| {
            warn!(job_id = job.id, source_key = %job.source_key, attempts = job.attempts.saturating_add(1), %error, "transcode job failed");
            error.to_string()
        });
        let terminal = failure.is_some() && job.attempts.saturating_add(1) >= job.max_attempts;
        self.jobs.finish(&job, failure.as_deref())?;
        if terminal {
            self.catalog.mark_preview_failed(&job.source_key)?;
        }
        Ok(true)
    }

    async fn process_job(&self, job: &TranscodeJob) -> anyhow::Result<()> {
        let _guard = self.catalog.lock_write(job.source_key.clone()).await;
        let Some(blob) = self.catalog.source(&job.source_key)? else {
            return self.forget(&job.source_key);
        };
        if blob.preview_hash.is_some() {
            return self.forget(&job.source_key);
        }
        let bytes = if blob.kind == Kind::Video {
            if !av::has_ffmpeg().await {
                anyhow::bail!("ffmpeg unavailable")
            }
            let url = self
                .storage
                .presign_get(&blob.key)
                .await
                .map_err(|_| anyhow::anyhow!("读取视频失败"))?;
            av::cover(&url, self.config.thumbnail_max_dimension).await?
        } else if blob.kind == Kind::Audio {
            let Some(image) = self
                .storage
                .audio_cover(&blob)
                .await
                .map_err(crate::storage::s3_error)?
            else {
                anyhow::bail!("没有可用的音频封面")
            };
            let max = self.config.thumbnail_max_dimension;
            tokio::task::spawn_blocking(move || encode_thumbnail(&image, max)).await??
        } else if blob.can_transform() {
            let source = self
                .storage
                .get_object(&blob.key)
                .await
                .map_err(crate::storage::s3_error)?;
            let decoder = format::decoder(&blob.content_type).context("原图格式不可解码")?;
            let image = tokio::task::spawn_blocking(move || {
                format::decode(&source, decoder, 16_384, 128 * 1024 * 1024)
            })
            .await??;
            let config = self.config.clone();
            tokio::task::spawn_blocking(move || {
                let image = config.watermark.apply_variant(image)?;
                encode_thumbnail(&image, config.thumbnail_max_dimension).context("生成缩略图失败")
            })
            .await??
        } else {
            anyhow::bail!("媒体不支持服务端预览")
        };
        self.store_thumbnail(&job.source_key, bytes).await
    }

    async fn store_thumbnail(&self, source_key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        let hash = digest(&bytes);
        let key = if source_key.starts_with(DIRECT_PREFIX) {
            preview_key(source_key, &hash)
        } else {
            thumbnail_key(source_key)
        };
        self.storage
            .put(&key, bytes, "image/webp")
            .await
            .map_err(|_| anyhow::anyhow!("写入缩略图失败"))?;
        self.catalog.mark_preview_ready(source_key, &hash)?;
        Ok(())
    }
}

fn encode_thumbnail(image: &DynamicImage, max_dimension: u32) -> image::ImageResult<Vec<u8>> {
    let thumbnail = image.thumbnail(max_dimension, max_dimension);
    let mut output = std::io::Cursor::new(Vec::new());
    thumbnail.write_to(&mut output, image::ImageFormat::WebP)?;
    Ok(output.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;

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
    }
}
