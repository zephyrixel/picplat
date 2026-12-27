use crate::config::AppConfig;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

#[derive(Clone, Debug, Serialize)]
pub struct ModerationPayload<'a> {
    pub event: &'static str,
    pub key: &'a str,
    pub sha256: &'a str,
    pub size: i64,
    pub content_type: &'a str,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
struct ModerationResponse {
    status: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModerationStatus {
    Approved,
    Rejected,
    Pending,
}

impl ModerationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Pending => "pending",
        }
    }
}

pub fn configured(config: &AppConfig) -> bool {
    config.moderation_webhook_url.is_some()
}

pub async fn notify(
    config: Arc<AppConfig>,
    payload: ModerationPayload<'_>,
) -> Result<ModerationStatus> {
    let Some(url) = config.moderation_webhook_url.as_deref() else {
        return Ok(ModerationStatus::Approved);
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(config.moderation_timeout_seconds))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let response = client.post(url).json(&payload).send().await?;
    if !response.status().is_success() {
        anyhow::bail!("审核钩子返回 HTTP {}", response.status());
    }
    let body = response
        .json::<ModerationResponse>()
        .await
        .unwrap_or(ModerationResponse { status: None });
    Ok(
        match body
            .status
            .as_deref()
            .unwrap_or("approved")
            .to_ascii_lowercase()
            .as_str()
        {
            "rejected" | "reject" | "blocked" => ModerationStatus::Rejected,
            "pending" | "review" => ModerationStatus::Pending,
            _ => ModerationStatus::Approved,
        },
    )
}

pub async fn notify_async(
    config: Arc<AppConfig>,
    catalog: Arc<crate::catalog::CatalogStore>,
    key: String,
    sha256: String,
    size: i64,
    content_type: String,
    width: Option<u32>,
    height: Option<u32>,
) {
    let payload = ModerationPayload {
        event: "upload",
        key: &key,
        sha256: &sha256,
        size,
        content_type: &content_type,
        width,
        height,
    };
    match notify(config, payload).await {
        Ok(status) => {
            if let Err(error) = catalog.set_moderation_status(&key, status.as_str()) {
                warn!(%error, key, "保存审核结果失败");
            } else {
                info!(key, status = status.as_str(), "内容审核完成");
            }
        }
        Err(error) => warn!(%error, key, "内容审核钩子失败，图片保持待审"),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn validate_status(status: &str) -> Result<ModerationStatus> {
    match status.to_ascii_lowercase().as_str() {
        "approved" | "approve" | "pass" => Ok(ModerationStatus::Approved),
        "rejected" | "reject" | "blocked" => Ok(ModerationStatus::Rejected),
        "pending" | "review" => Ok(ModerationStatus::Pending),
        other => Err(anyhow::anyhow!("无效的审核结果: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn moderation_status_names_are_stable() {
        assert_eq!(validate_status("pass").unwrap().as_str(), "approved");
        assert_eq!(validate_status("review").unwrap().as_str(), "pending");
        assert!(validate_status("unknown").is_err());
    }

    #[tokio::test]
    async fn webhook_receives_upload_event_and_returns_status() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0_u8; 4096];
            let size = tokio::io::AsyncReadExt::read(&mut stream, &mut request)
                .await
                .unwrap();
            let request = String::from_utf8_lossy(&request[..size]);
            assert!(request.contains("\"event\":\"upload\""));
            let body = r#"{"status":"rejected"}"#;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes())
                .await
                .unwrap();
        });
        let mut config =
            crate::config::AppConfig::test_auth_defaults(std::path::PathBuf::from(":memory:"));
        config.moderation_webhook_url = Some(format!("http://{address}"));
        let result = notify(
            Arc::new(config),
            ModerationPayload {
                event: "upload",
                key: "x",
                sha256: "digest",
                size: 3,
                content_type: "image/png",
                width: Some(1),
                height: Some(1),
            },
        )
        .await
        .unwrap();
        assert_eq!(result, ModerationStatus::Rejected);
        server.await.unwrap();
    }
}
