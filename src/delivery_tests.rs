//! Exercise the real router and AWS SDK against loopback HTTP services.
use super::*;
use crate::{
    auth::AuthStore,
    catalog::CatalogStore,
    links::{Referers, Signing},
    storage::Storage,
};
use aws_sdk_s3::config::{Credentials, Region};
use axum::{
    http::{Method, StatusCode},
    response::IntoResponse,
    Json,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;
use uuid::Uuid;

async fn listen(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn config() -> AppConfig {
    let mut config = AppConfig::test_auth_defaults(":memory:".into());
    config.auth_enabled = false;
    config.bucket = Some("pictures".into());
    config.s3_public_base_url = Some("https://objects.example.org".into());
    config.rate_limit_api = 0;
    config
}

fn test_png() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

async fn state(config: AppConfig) -> (AppState, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let s3 = move |request: Request<Body>| async move {
        seen.fetch_add(1, Ordering::SeqCst);
        let path = request.uri().path();
        match *request.method() {
            Method::PUT | Method::DELETE => StatusCode::OK.into_response(),
            Method::HEAD if path.contains("/_index/") => StatusCode::NOT_FOUND.into_response(),
            Method::GET if path.ends_with("/missing.png") || path.ends_with("/1x0-q82.webp") => {
                StatusCode::NOT_FOUND.into_response()
            }
            Method::GET if path.ends_with("/source.png") => {
                ([(header::CONTENT_TYPE, "image/png")], test_png()).into_response()
            }
            Method::GET if path.trim_end_matches('/') == "/pictures" => (
                [(header::CONTENT_TYPE, "application/xml")],
                concat!(
                    "<ListBucketResult><IsTruncated>false</IsTruncated>",
                    "<Contents><Key>a.png</Key><Size>5</Size></Contents></ListBucketResult>"
                ),
            )
                .into_response(),
            _ => {
                let kind = if path.ends_with(".webp") {
                    "image/webp"
                } else {
                    "image/png"
                };
                ([(header::CONTENT_TYPE, kind)], "image").into_response()
            }
        }
    };
    let endpoint = listen(Router::new().fallback(s3)).await;
    let client = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version_latest()
            .region(Region::new(config.region.clone()))
            .credentials_provider(Credentials::new(
                Uuid::new_v4().to_string(),
                Uuid::new_v4().to_string(),
                None,
                None,
                "loopback",
            ))
            .endpoint_url(endpoint)
            .force_path_style(true)
            .build(),
    );
    let config = Arc::new(config);
    (
        AppState {
            storage: Storage {
                config: config.clone(),
                client: Some(client),
            },
            auth: AuthStore::open(&config).unwrap().map(Arc::new),
            stats: config
                .stats_db_path
                .as_deref()
                .map(|path| Arc::new(stats::AccessStats::open(path).unwrap())),
            catalog: Arc::new(CatalogStore::open(":memory:").unwrap()),
            metrics: Arc::new(metrics::AppMetrics::new()),
            config,
            purge: None,
            transcode: None,
        },
        requests,
    )
}

async fn send(app: &Router, request: http::request::Builder) -> Response {
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: Response) -> Value {
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn unconfigured_links_remain_public_immutable_redirects() {
    let (state, _) = state(config()).await;
    let app = router(state);
    for path in ["/i/a.png", "/v/a.png", "/i/a.png?w=50", "/v/a.png?exp=0"] {
        let response = send(
            &app,
            Request::get(path).header(header::REFERER, "https://elsewhere.test/"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        if path == "/i/a.png" {
            assert_eq!(location, "https://objects.example.org/a.png");
        } else {
            assert!(location.starts_with("https://objects.example.org/_variants/"));
        }
    }
    let gallery = json_body(send(&app, Request::get("/api/images")).await).await;
    let item = &gallery["items"][0];
    assert_eq!(item["url"], "/i/a.png");
    assert_eq!(item["variant_url"], "/v/a.png");
    assert_eq!(item["thumbnail_url"], "/i/_thumbs/a.png.webp");
    assert!(item.get("expires_at").is_none() && item.get("preview_url").is_none());
    assert_eq!(
        send(&app, Request::get("/api/stats")).await.status(),
        StatusCode::NOT_IMPLEMENTED
    );
}

#[tokio::test]
async fn protected_requests_check_before_storage_and_count_successful_gets() {
    let mut config = config();
    let signer = Signing::new(&Uuid::new_v4().to_string(), 3600).unwrap();
    config.links.signing = Some(signer.clone());
    config.links.referers = Some(Referers::new("*.example.org", false, None).unwrap());
    config.stats_db_path = Some(":memory:".into());
    config.public_base_url = Some("https://cdn.example.org".into());
    let (state, seen) = state(config).await;
    let app = router(state);
    let now = chrono::Utc::now().timestamp();
    let direct = signer.sign("/i/a.png", now + 60);
    let allowed =
        |path: &str| Request::get(path).header(header::REFERER, "https://blog.example.org/");
    for (request, status) in [
        (allowed("/i/a.png"), StatusCode::FORBIDDEN),
        (allowed(&signer.sign("/v/a.png", now - 1)), StatusCode::GONE),
        (allowed(&format!("{direct}&w=12")), StatusCode::FORBIDDEN),
        (Request::get(&direct), StatusCode::FORBIDDEN),
        (
            Request::get(&direct).header(header::REFERER, "https://other.test/"),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let response = send(&app, request).await;
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
    }
    assert_eq!(seen.load(Ordering::SeqCst), 0);

    let response = send(&app, Request::get("/api/images")).await;
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let gallery = json_body(response).await;
    let item = &gallery["items"][0];
    assert!(item["url"]
        .as_str()
        .unwrap()
        .starts_with("https://cdn.example.org/i/"));
    for field in ["preview_url", "thumbnail_url"] {
        let path = item[field].as_str().unwrap();
        assert!(path.starts_with("/i/"));
        let response = send(
            &app,
            Request::get(path)
                .header(header::HOST, "gallery.test")
                .header(header::REFERER, "https://gallery.test/"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert!(!response.headers().contains_key(header::LOCATION));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "image"
        );
    }
    let variant = item["variant_url"]
        .as_str()
        .unwrap()
        .strip_prefix("https://cdn.example.org")
        .unwrap();
    for path in [variant, &signer.sign("/i/a.png?w=40", now + 60)] {
        let response = send(&app, allowed(path)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/webp");
    }
    let head = Request::head(&direct).header(header::REFERER, "https://blog.example.org/");
    assert_eq!(send(&app, head).await.status(), StatusCode::OK);
    assert_eq!(
        send(&app, allowed(&signer.sign("/i/missing.png", now + 60)))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    for path in ["/api/stats", "/api/stats?key=a.png"] {
        let counts = json_body(send(&app, Request::get(path)).await).await;
        assert_eq!(counts["direct"], 1);
        assert_eq!(counts["variant"], 2);
        assert_eq!(counts["total"], 3);
    }
}

#[tokio::test]
async fn signing_and_stats_observe_account_boundaries() {
    let mut config = config();
    config.auth_enabled = true;
    config.links.signing = Some(Signing::new(&Uuid::new_v4().to_string(), 60).unwrap());
    config.stats_db_path = Some(":memory:".into());
    let (state, _) = state(config).await;
    let (_, token) = state
        .auth
        .as_ref()
        .unwrap()
        .create_token(1, "test")
        .unwrap();
    let stats = state.stats.as_ref().unwrap();
    for id in [1, 10] {
        stats.record(format!("users/{id}/a.png"), false);
    }
    let app = router(state);
    let auth = || format!("Bearer {token}");
    assert_eq!(
        send(&app, Request::get("/api/stats")).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let counts = json_body(
        send(
            &app,
            Request::get("/api/stats").header(header::AUTHORIZATION, auth()),
        )
        .await,
    )
    .await;
    assert_eq!(counts["total"], 1);
    let other = Request::get("/api/stats?key=users/10/a.png").header(header::AUTHORIZATION, auth());
    assert_eq!(send(&app, other).await.status(), StatusCode::FORBIDDEN);
    for (key, ttl, expected) in [
        ("users/10/a.png", 10, StatusCode::FORBIDDEN),
        ("users/1/../a.png", 10, StatusCode::BAD_REQUEST),
        ("users/1/a.png", 61, StatusCode::BAD_REQUEST),
        ("users/1/a.png", 10, StatusCode::OK),
    ] {
        let request = Request::post("/api/images/sign?w=100&f=webp")
            .header(header::AUTHORIZATION, auth())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"key": key, "ttl_seconds": ttl}).to_string(),
            ))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
        if expected == StatusCode::OK {
            let signed = json_body(response).await;
            let path = signed["url"].as_str().unwrap();
            assert!(path.starts_with("/v/users/1/a.png?w=100&"));
            assert_eq!(
                send(&app, Request::get(path)).await.status(),
                StatusCode::OK
            );
        }
    }
}

#[tokio::test]
async fn image_mutations_enqueue_vendor_neutral_purges() {
    let (sender, mut events) = tokio::sync::mpsc::channel(4);
    let endpoint = listen(Router::new().fallback(
        move |method: Method, Json(body): Json<Value>| {
            let sender = sender.clone();
            async move {
                sender.send((method, body)).await.unwrap();
                // An unsuccessful hook must never undo a successful mutation.
                StatusCode::BAD_GATEWAY
            }
        },
    ))
    .await;
    let (mut state, _) = state(config()).await;
    let (queue, worker) = purge::PurgeHook::new(&endpoint, "PURGE", None)
        .unwrap()
        .start();
    state.purge = Some(queue);
    let app = router(state);
    let mut multipart = b"--image\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    multipart.extend_from_slice(&test_png());
    multipart.extend_from_slice(b"\r\n--image--\r\n");
    let upload = Request::post("/api/upload")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=image")
        .body(Body::from(multipart))
        .unwrap();
    let item = json_body(app.clone().oneshot(upload).await.unwrap()).await;
    let key = item["key"].as_str().unwrap();
    let delete = Request::delete("/api/images")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"keys": [key]}).to_string()))
        .unwrap();
    assert_eq!(app.oneshot(delete).await.unwrap().status(), StatusCode::OK);
    tokio::time::timeout(std::time::Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    for expected in ["upsert", "delete"] {
        let (method, body) = events.recv().await.unwrap();
        assert_eq!(method.as_str(), "PURGE");
        assert_eq!(body["event"], expected);
        assert_eq!(body["key"], key);
        let urls = body["urls"].as_array().unwrap();
        for field in ["url", "thumbnail_url", "variant_url"] {
            assert!(urls.contains(&item[field]));
        }
        assert_eq!(
            body["prefixes"][3],
            format!(
                "https://objects.example.org/{}",
                storage::variant_prefix(key)
            )
        );
    }
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn referer_only_serves_cached_and_new_variants_without_extra_reads() {
    let mut config = config();
    config.links.referers = Some(Referers::new("example.org", true, None).unwrap());
    let (state, seen) = state(config).await;
    let app = router(state);
    let denied = Request::get("/v/source.png").header(header::REFERER, "https://other.test/");
    assert_eq!(send(&app, denied).await.status(), StatusCode::FORBIDDEN);
    let hit = send(&app, Request::get("/v/source.png")).await;
    assert_eq!(hit.status(), StatusCode::OK);
    assert_eq!(seen.load(Ordering::SeqCst), 1);

    let miss = send(&app, Request::get("/v/source.png?w=1")).await;
    assert_eq!(miss.status(), StatusCode::OK);
    assert_eq!(miss.headers()[header::CONTENT_TYPE], "image/webp");
    let bytes = miss.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 1);
    // Cache miss, original GET and variant PUT. No read-back after encoding.
    assert_eq!(seen.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn stats_alone_do_not_add_s3_requests_or_change_redirects() {
    let mut config = config();
    config.stats_db_path = Some(":memory:".into());
    let (state, seen) = state(config).await;
    let app = router(state);
    let response = send(&app, Request::get("/i/a.png")).await;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    assert_eq!(
        send(&app, Request::get("/v/a.png")).await.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    let counts = json_body(send(&app, Request::get("/api/stats?key=a.png")).await).await;
    assert_eq!(
        counts,
        json!({"key": "a.png", "direct": 1, "variant": 1, "total": 2})
    );
}
