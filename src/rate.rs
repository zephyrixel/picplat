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
    requests: AtomicUsize,
}

impl Limit {
    pub fn per_minute(rate: u32) -> Arc<Self> {
        Arc::new(Self {
            peers: NonZeroU32::new(rate).map(|n| RateLimiter::keyed(Quota::per_minute(n))),
            requests: AtomicUsize::new(0),
        })
    }
}

pub async fn check(State(limit): State<Arc<Limit>>, request: Request, next: Next) -> Response {
    if let Some(peers) = &limit.peers {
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
            return api_error(StatusCode::TOO_MANY_REQUESTS, "请求过于频繁，请稍后再试")
                .into_response();
        }
    }
    next.run(request).await
}
