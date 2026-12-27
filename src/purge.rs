use crate::{
    links::encoded_key,
    storage::{thumbnail_key, variant_prefix, Storage},
};
use anyhow::{ensure, Context};
use reqwest::{header, redirect, Client, Method, Url};
use serde::Serialize;
use std::time::Duration;
use tokio::{sync::mpsc, task::JoinHandle};
use tracing::warn;

#[derive(Clone)]
pub struct PurgeHook {
    client: Client,
    endpoint: Url,
    method: Method,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Upsert,
    Delete,
}

#[derive(Serialize)]
struct Invalidation {
    event: Change,
    key: String,
    urls: [String; 5],
    prefixes: [String; 4],
}

impl PurgeHook {
    pub fn new(url: &str, method: &str, token: Option<&str>) -> anyhow::Result<Self> {
        let endpoint = Url::parse(url).context("invalid CDN_PURGE_URL")?;
        ensure!(
            matches!(endpoint.scheme(), "http" | "https")
                && endpoint.username().is_empty()
                && endpoint.password().is_none(),
            "CDN_PURGE_URL must use HTTP(S) without credentials"
        );
        let method = Method::from_bytes(method.to_ascii_uppercase().as_bytes())?;
        ensure!(
            matches!(method.as_str(), "POST" | "PURGE" | "DELETE"),
            "invalid CDN_PURGE_METHOD"
        );
        let mut headers = header::HeaderMap::new();
        if let Some(token) = token {
            let mut value = header::HeaderValue::from_str(&format!("Bearer {token}"))
                .context("invalid CDN_PURGE_TOKEN")?;
            value.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, value);
        }
        let client = Client::builder()
            .default_headers(headers)
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            client,
            endpoint,
            method,
        })
    }

    pub fn start(self) -> (PurgeQueue, JoinHandle<()>) {
        let (sender, mut receiver) = mpsc::channel::<Invalidation>(1024);
        let worker = tokio::spawn(async move {
            while let Some(payload) = receiver.recv().await {
                let result = self
                    .client
                    .request(self.method.clone(), self.endpoint.clone())
                    .json(&payload)
                    .send()
                    .await;
                match result {
                    Ok(response) if response.status().is_success() => {}
                    Ok(response) => {
                        warn!(status = %response.status(), key = %payload.key, "CDN purge rejected")
                    }
                    // Request errors may include a confidential webhook URL.
                    Err(error) => {
                        warn!(timeout = error.is_timeout(), key = %payload.key, "CDN purge failed")
                    }
                }
            }
        });
        (PurgeQueue(sender), worker)
    }
}

#[derive(Clone)]
pub struct PurgeQueue(mpsc::Sender<Invalidation>);

impl PurgeQueue {
    pub fn invalidate(&self, storage: &Storage, key: &str, event: Change) {
        let thumbnail = thumbnail_key(key);
        let urls = [
            storage.public_url(&format!("/i/{}", encoded_key(key))),
            storage.public_url(&format!("/v/{}", encoded_key(key))),
            storage.public_url(&format!("/i/{}", encoded_key(&thumbnail))),
            storage.object_url(key),
            storage.object_url(&thumbnail),
        ];
        let prefixes = [
            format!("{}?", urls[0]),
            format!("{}?", urls[1]),
            format!("{}?", urls[2]),
            storage.object_url(&variant_prefix(key)),
        ];
        let payload = Invalidation {
            event,
            key: key.to_owned(),
            urls,
            prefixes,
        };
        if self.0.try_send(payload).is_err() {
            warn!(key, "CDN purge queue unavailable");
        }
    }
}
