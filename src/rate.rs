use crate::error::api_error;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use std::{
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

pub struct Limit {
    peers: Option<DefaultKeyedRateLimiter<IpAddr>>,
    multipart_parts: Option<DefaultKeyedRateLimiter<IpAddr>>,
    requests: AtomicUsize,
}

impl Limit {
    pub fn per_minute(rate: u32) -> Arc<Self> {
        Arc::new(Self {
            peers: NonZeroU32::new(rate).map(|n| RateLimiter::keyed(Quota::per_minute(n))),
            multipart_parts: None,
            requests: AtomicUsize::new(0),
        })
    }

    // Multipart initiation and completion stay within the normal upload
    // budget. Individual parts get a separate bounded budget so a valid
    // 256 MiB upload (32 default-sized parts) cannot consume all of it before
    // the completion request arrives.
    pub fn upload_per_minute(rate: u32) -> Arc<Self> {
        let parts = rate.checked_mul(4).map(|value| value.max(120));
        Arc::new(Self {
            peers: NonZeroU32::new(rate).map(|n| RateLimiter::keyed(Quota::per_minute(n))),
            multipart_parts: parts
                .and_then(NonZeroU32::new)
                .map(|n| RateLimiter::keyed(Quota::per_minute(n))),
            requests: AtomicUsize::new(0),
        })
    }
}

pub async fn check(State(limit): State<Arc<Limit>>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let part_request = path.contains("/upload/multipart/") && path.contains("/parts/");
    let peers = if part_request {
        limit.multipart_parts.as_ref().or(limit.peers.as_ref())
    } else {
        limit.peers.as_ref()
    };
    if let Some(peers) = peers {
        // Use the socket peer. Forwarding headers on a public port are untrusted.
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|v| v.0.ip().to_canonical())
            .unwrap_or(IpAddr::from([127, 0, 0, 1]));
        if limit.requests.fetch_add(1, Ordering::Relaxed) % 1024 == 0 {
            peers.retain_recent();
        }
        if peers.check_key(&peer).is_err() {
            let mut response = api_error(StatusCode::TOO_MANY_REQUESTS, "请求过于频繁，请稍后再试")
                .into_response();
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("60"),
            );
            return response;
        }
    }
    next.run(request).await
}
