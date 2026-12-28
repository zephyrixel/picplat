//! Exercise the real router and AWS SDK against loopback HTTP services.
use super::*;
use crate::{
    catalog::CatalogStore,
    links::{Referers, Signing},
    model::{Blob, Media, Metadata, Visibility},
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
    let mut config = AppConfig::test_defaults();
    config.admin_token_hash = Some(model::digest(b"admin"));
    config.bucket = Some("pictures".into());
    config.rate_limit_upload = 0;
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

async fn state(mut config: AppConfig) -> (AppState, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let s3 = move |request: Request<Body>| async move {
        seen.fetch_add(1, Ordering::SeqCst);
        let path = request.uri().path();
        match *request.method() {
            Method::PUT | Method::DELETE => StatusCode::OK.into_response(),
            Method::GET if path.ends_with("/missing.png") || path.ends_with("/1x0-q82.webp") => {
                StatusCode::NOT_FOUND.into_response()
            }
            Method::GET if request.headers().contains_key(header::RANGE) => {
                // Only the requested part is ever available to the SDK.
                let range = request.headers()[header::RANGE].to_str().unwrap();
                let (start, end) = range
                    .strip_prefix("bytes=")
                    .unwrap()
                    .split_once('-')
                    .unwrap();
                let bytes = if path.ends_with("/source.png") {
                    test_png()
                } else {
                    b"image".to_vec()
                };
                let part =
                    bytes[start.parse::<usize>().unwrap()..=end.parse::<usize>().unwrap()].to_vec();
                (
                    StatusCode::PARTIAL_CONTENT,
                    [(
                        header::CONTENT_RANGE,
                        format!("bytes {start}-{end}/{}", bytes.len()),
                    )],
                    part,
                )
                    .into_response()
            }
            Method::GET if path.ends_with(".mp4") => VIDEO.into_response(),
            Method::GET if path.ends_with(".wav") => AUDIO.into_response(),
            Method::GET if path.ends_with(".svg") => SVG.into_response(),
            Method::GET if path.ends_with("/source.png") => {
                ([(header::CONTENT_TYPE, "image/png")], test_png()).into_response()
            }
            Method::GET if path.trim_end_matches('/') == "/pictures" => (
                [(header::CONTENT_TYPE, "application/xml")],
                concat!(
                    "<ListBucketResult><IsTruncated>false</IsTruncated>",
                    "</ListBucketResult>"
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
    let endpoint = listen(Router::new().fallback(s3).layer(middleware::from_fn(
        |request: Request<Body>, next: Next| async move {
            let mut response = next.run(request).await;
            response
                .headers_mut()
                .insert(header::ETAG, r#""test""#.parse().unwrap());
            response.headers_mut().insert(
                header::LAST_MODIFIED,
                "Tue, 15 Nov 1994 12:45:26 GMT".parse().unwrap(),
            );
            response
        },
    )))
    .await;
    config.endpoint = Some(endpoint.clone());
    let config = Arc::new(config);
    let storage = loopback_storage(config.clone(), endpoint);
    let catalog = Arc::new(CatalogStore::open(":memory:").unwrap());
    for (i, key) in ["a.png", "source.png", "missing.png"]
        .into_iter()
        .enumerate()
    {
        let mut item = Media::new(
            Blob {
                preview_hash: None,
                key: key.into(),
                sha256: model::digest(key.as_bytes()),
                size: if key == "source.png" {
                    test_png().len() as i64
                } else {
                    5
                },
                content_type: "image/png".into(),
                kind: crate::model::Kind::Image,
                duration: None,
                width: Some(2),
                height: Some(2),
            },
            Metadata {
                display_name: "海边 📷.png".into(),
                visibility: if i == 0 {
                    Visibility::Public
                } else {
                    Visibility::Unlisted
                },
                tags: vec![],
            },
        );
        item.id = Uuid::from_u128(i as u128 + 1).to_string();
        item.legacy_key = Some(key.into());
        catalog.insert(&item).unwrap();
    }
    let transcode = Arc::new(transcode::TranscodeQueue::new(
        catalog::JobStore::open(":memory:").unwrap(),
        storage.clone(),
        catalog.clone(),
        config.clone(),
    ));
    (
        AppState {
            storage,
            catalog,
            transcode,
            stats: config.stats_db_path.as_deref().map(|path| {
                Arc::new(stats::AccessStats::start(
                    catalog::AccessStore::open(path).unwrap(),
                    None,
                ))
            }),
            metrics: Arc::new(metrics::AppMetrics::new()),
            config,
            purge: None,
        },
        requests,
    )
}

fn loopback_storage(config: Arc<AppConfig>, endpoint: String) -> Storage {
    let credentials =
        aws_credential_types::provider::SharedCredentialsProvider::new(Credentials::new(
            Uuid::new_v4().to_string(),
            Uuid::new_v4().to_string(),
            None,
            None,
            "loopback",
        ));
    let client = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version_latest()
            .region(Region::new(config.region.clone()))
            .credentials_provider(credentials.clone())
            .endpoint_url(endpoint)
            .force_path_style(true)
            .build(),
    );
    Storage::new(config, Some((client, credentials))).unwrap()
}

async fn send(app: &Router, request: http::request::Builder) -> Response {
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: Response) -> Value {
    json_response(response, StatusCode::OK).await
}

async fn json_response(response: Response, expected: StatusCode) -> Value {
    assert_eq!(response.status(), expected);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn invalid_cursor_and_metadata_are_client_errors_before_storage() {
    let (state, requests) = state(config()).await;
    let app = router(state);
    let invalid = send(&app, Request::get("/api/media?cursor=invalid")).await;
    assert_eq!(
        json_response(invalid, StatusCode::BAD_REQUEST).await,
        json!({"error": "游标无效或筛选条件已改变"})
    );
    let request = Request::post("/api/upload/multipart")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"filename":"/","size":9000000}"#))
        .unwrap();
    let invalid = app.oneshot(request).await.unwrap();
    assert_eq!(
        json_response(invalid, StatusCode::BAD_REQUEST).await,
        json!({"error":"文件名不能为空且最多 1024 字节"})
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn multipart_parts_are_body_limited_before_session_or_storage_reads() {
    let mut c = config();
    c.multipart_chunk_bytes = 5 * 1024 * 1024;
    let (state, requests) = state(c).await;
    let app = router(state);
    let response = app
        .oneshot(
            Request::post("/api/upload/multipart/missing/parts/1")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(vec![0; 5 * 1024 * 1024 + 1]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn configured_but_unavailable_storage_is_degraded() {
    let (mut state, _) = state(config()).await;
    state.storage = Storage::new(state.config.clone(), None).unwrap();
    let app = router(state);
    let response = send(&app, Request::get("/api/health")).await;
    let health = json_response(response, StatusCode::SERVICE_UNAVAILABLE).await;
    assert_eq!(health["status"], "degraded");
    assert_eq!(health["storage_configured"], true);
    assert_eq!(health["storage_ready"]["ready"], false);
    assert!(health["storage_ready"]["error"].is_string());
    assert_eq!(health["watermark_scope"], "off");
}

#[tokio::test]
async fn delivery_is_bound_to_the_catalog_and_uses_the_display_name() {
    let (state, seen) = state(config()).await;
    let app = router(state);
    for key in [
        "_media/foo.json",
        "_blobs/abc.png",
        "_variants/foo",
        "_staging/foo",
        "_index/sha256/x",
        "unknown",
    ] {
        assert_eq!(
            send(&app, Request::get(format!("/i/{key}"))).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let gallery = json_body(send(&app, Request::get("/api/media")).await).await;
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    assert_eq!(gallery["items"].as_array().unwrap().len(), 1);
    let item = &gallery["items"][0];
    let id = Uuid::from_u128(1);
    assert_eq!(item["url"], format!("/i/{id}"));
    assert_eq!(item["variant_url"], format!("/v/{id}"));
    assert_eq!(item["thumbnail_url"], format!("/i/{id}?thumbnail=1"));
    assert!(item.get("expires_at").is_none() && item.get("preview_url").is_none());
    for path in [
        "/i/a.png",
        "/v/a.png",
        &format!("/i/{id}?thumbnail=1"),
        "/i/a.png?w=50",
        "/v/a.png?exp=0",
        &format!("/i/{id}.png"),
    ] {
        let response = send(
            &app,
            Request::get(path).header(header::REFERER, "https://elsewhere.test/"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert!(!response.headers().contains_key(header::LOCATION));
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "inline; filename*=UTF-8''%E6%B5%B7%E8%BE%B9%20%F0%9F%93%B7.png"
        );
    }
    assert_eq!(
        send(
            &app,
            Request::get("/api/admin/stats").header("x-admin-token", "admin")
        )
        .await
        .status(),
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
    config.links.public_base_url = Some("https://cdn.example.org".into());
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

    let response = send(&app, Request::get("/api/media")).await;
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
    for path in [
        "/api/admin/stats",
        &format!("/api/admin/stats?id={}", Uuid::from_u128(1)),
    ] {
        let counts =
            json_body(send(&app, Request::get(path).header("x-admin-token", "admin")).await).await;
        assert_eq!(counts["direct"], 1);
        assert_eq!(counts["variant"], 2);
        assert_eq!(counts["total"], 3);
    }
}

#[tokio::test]
async fn rate_limits_use_independent_peer_buckets() {
    let mut c = config();
    c.rate_limit_api = 1;
    c.rate_limit_upload = 1;
    let (state, _) = state(c).await;
    let app = router(state);
    let peer = |ip| axum::extract::ConnectInfo(std::net::SocketAddr::from(([192, 0, 2, ip], 3000)));
    for ip in [1, 2] {
        assert_eq!(
            send(&app, Request::get("/api/media").extension(peer(ip)))
                .await
                .status(),
            StatusCode::OK
        );
        let limited = send(
            &app,
            Request::get("/api/media")
                .header("x-forwarded-for", "1.1.1.1")
                .extension(peer(ip)),
        )
        .await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limited.headers()[header::RETRY_AFTER], "60");
        assert_eq!(
            send(&app, Request::post("/api/upload").extension(peer(ip)))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(
                &app,
                Request::post("/api/upload/multipart").extension(peer(ip))
            )
            .await
            .status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        for _ in 0..2 {
            assert_eq!(
                send(
                    &app,
                    Request::post("/api/upload/multipart/session/parts/1").extension(peer(ip))
                )
                .await
                .status(),
                StatusCode::NOT_FOUND
            );
        }
    }
}

#[tokio::test]
async fn admin_can_review_pending_media_and_read_reports_without_leaking_links() {
    let (state, _) = state(config()).await;
    let mut pending = Media::new(
        state
            .catalog
            .get(&Uuid::from_u128(1).to_string())
            .unwrap()
            .unwrap()
            .blob,
        Metadata {
            display_name: "pending.png".into(),
            visibility: Visibility::Public,
            ..Default::default()
        },
    );
    pending.id = Uuid::from_u128(99).to_string();
    pending.management_token_hash = Some(model::digest(b"receipt"));
    pending.moderation_status = model::ModerationStatus::Pending;
    state.catalog.insert(&pending).unwrap();
    let id = pending.id.clone();
    let app = router(state);

    assert_eq!(
        send(&app, Request::get("/api/admin/media")).await.status(),
        StatusCode::FORBIDDEN
    );
    let queue = json_body(
        send(
            &app,
            Request::get("/api/admin/media").header("x-admin-token", "admin"),
        )
        .await,
    )
    .await;
    assert_eq!(queue["items"].as_array().unwrap().len(), 1);
    assert!(queue["items"][0].get("url").is_none());
    assert_eq!(
        send(&app, Request::get(format!("/api/admin/media/{id}/content")))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let content = send(
        &app,
        Request::get(format!("/api/admin/media/{id}/content")).header("x-admin-token", "admin"),
    )
    .await;
    assert_eq!(content.status(), StatusCode::OK);
    assert_eq!(
        content.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        send(&app, Request::get(format!("/api/media/{id}")))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let receipt = json_body(
        send(
            &app,
            Request::get(format!("/api/media/{id}")).header("x-management-token", "receipt"),
        )
        .await,
    )
    .await;
    assert_eq!(receipt["moderation_status"], "pending");
    assert!(receipt.get("download_url").is_none());

    let reject = app
        .clone()
        .oneshot(
            Request::patch(format!("/api/admin/media/{id}"))
                .header("x-admin-token", "admin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"moderation_status":"rejected"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reject.status(), StatusCode::OK);
    let reject = json_body(reject).await;
    assert_eq!(reject["moderation_status"], "rejected");
    assert!(reject.get("url").is_none());

    let approve = app
        .clone()
        .oneshot(
            Request::patch(format!("/api/admin/media/{id}"))
                .header("x-admin-token", "admin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"moderation_status":"approved"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let approve = json_body(approve).await;
    assert_eq!(approve["moderation_status"], "approved");
    assert!(approve["url"].is_string());
    let report = app
        .clone()
        .oneshot(
            Request::post(format!("/api/media/{id}/report"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"reason":"copyright"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(report.status(), StatusCode::CREATED);
    let reports = json_body(
        send(
            &app,
            Request::get("/api/admin/reports?limit=1").header("x-admin-token", "admin"),
        )
        .await,
    )
    .await;
    assert_eq!(reports["items"].as_array().unwrap().len(), 1);
    assert_eq!(reports["items"][0]["media_id"], id);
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
    let upload = form_upload(&test_png());
    let result = json_body(app.clone().oneshot(upload).await.unwrap()).await;
    let item = &result["media"];
    let key = item["id"].as_str().unwrap();
    let delete = Request::delete(format!("/api/media/{key}"))
        .header(
            "x-management-token",
            result["management_token"].as_str().unwrap(),
        )
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.oneshot(delete).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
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
        assert_eq!(body["prefixes"][2], format!("/i/{key}."));
    }
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn user_deletion_requires_the_receipt_token_and_removes_all_routes() {
    let (state, _) = state(config()).await;
    let app = router(state);
    let uploaded = json_body(app.clone().oneshot(form_upload(&test_png())).await.unwrap()).await;
    let media = uploaded["media"].clone();
    let id = media["id"].as_str().unwrap();
    let path = format!("/api/media/{id}");
    for request in [
        Request::delete(&path),
        Request::delete(&path).header("x-management-token", "wrong"),
    ] {
        assert_eq!(send(&app, request).await.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(
        send(
            &app,
            Request::delete("/api/media/00000000-0000-0000-0000-000000000001")
                .header("x-management-token", "admin"),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            Request::delete(&path).header(
                "x-management-token",
                uploaded["management_token"].as_str().unwrap()
            ),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&app, Request::delete(&path)).await.status(),
        StatusCode::NOT_FOUND
    );
    for path in [
        path.clone(),
        media["url"].as_str().unwrap().to_owned(),
        media["variant_url"].as_str().unwrap().to_owned(),
    ] {
        assert_eq!(
            send(&app, Request::get(path)).await.status(),
            StatusCode::NOT_FOUND
        );
    }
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
    assert_eq!(hit.headers()[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(seen.load(Ordering::SeqCst), 1);

    let miss = send(&app, Request::get("/v/source.png?w=1")).await;
    assert_eq!(miss.status(), StatusCode::OK);
    assert_eq!(miss.headers()[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(miss.headers()[header::CONTENT_TYPE], "image/webp");
    let bytes = miss.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 1);
    // Cache miss, original GET and variant PUT. No read-back after encoding.
    assert_eq!(seen.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn stats_are_admin_only_and_do_not_add_reads() {
    let mut c = config();
    c.stats_db_path = Some(":memory:".into());
    let (state, seen) = state(c).await;
    let app = router(state);
    for path in ["/i/a.png", "/v/a.png"] {
        assert_eq!(
            send(&app, Request::get(path)).await.status(),
            StatusCode::OK
        );
    }
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    let id = Uuid::from_u128(1).to_string();
    let path = format!("/api/admin/stats?id={id}");
    assert_eq!(
        send(&app, Request::get(&path)).await.status(),
        StatusCode::FORBIDDEN
    );
    let counts =
        json_body(send(&app, Request::get(path).header("x-admin-token", "admin")).await).await;
    assert_eq!(counts, json!({"id":id,"direct":1,"variant":1,"total":2}));
}

fn form_upload(bytes: &[u8]) -> Request<Body> {
    let mut form = b"--image\r\nContent-Disposition: form-data; name=\"visibility\"\r\n\r\npublic\r\n--image\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    form.extend_from_slice(bytes);
    form.extend_from_slice(b"\r\n--image--\r\n");
    Request::post("/api/upload")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=image")
        .body(Body::from(form))
        .unwrap()
}

#[tokio::test]
async fn moderation_runs_on_every_upload_without_deleting_shared_bytes() {
    let calls = Arc::new(AtomicUsize::new(0));
    let responses = calls.clone();
    let endpoint = listen(Router::new().fallback(move |Json(payload): Json<Value>| {
        let n = responses.fetch_add(1, Ordering::SeqCst);
        async move {
            assert_eq!(payload["event"], "upload");
            assert!(payload["key"].as_str().unwrap().starts_with("_blobs/"));
            assert!(payload.get("management_token").is_none());
            Json(json!({"status":match n {0=>"approved",1=>"pending",_=>"rejected"}}))
        }
    }))
    .await;
    let mut c = config();
    c.moderation_webhook_url = Some(endpoint);
    c.moderation_sync = true;
    let (state, seen) = state(c).await;
    let app = router(state);
    let png = test_png();
    let first = json_body(app.clone().oneshot(form_upload(&png)).await.unwrap()).await;
    let pending = json_body(app.clone().oneshot(form_upload(&png)).await.unwrap()).await;
    assert_eq!(pending["media"]["moderation_status"], "pending");
    let id = pending["media"]["id"].as_str().unwrap();
    for path in [
        format!("/i/{id}"),
        format!("/v/{id}"),
        format!("/api/media/{id}"),
    ] {
        assert_eq!(
            send(&app, Request::get(path)).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let gallery = json_body(send(&app, Request::get("/api/media")).await).await;
    assert_eq!(gallery["items"].as_array().unwrap().len(), 2);
    let writes = seen.load(Ordering::SeqCst);
    let rejected = app.clone().oneshot(form_upload(&png)).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let instant = Request::post("/api/upload/instant")
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            "x-management-token",
            first["management_token"].as_str().unwrap(),
        )
        .body(Body::from(
            json!({"source_id":first["media"]["id"],"display_name":"other.png"}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(instant).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(seen.load(Ordering::SeqCst), writes);
    assert_eq!(
        send(&app, Request::get(first["media"]["url"].as_str().unwrap()))
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn size_limits_precede_storage_writes() {
    let mut c = config();
    c.max_upload_bytes = 10;
    c.max_audio_upload_bytes = 10;
    c.max_video_upload_bytes = 10;
    let (state, seen) = state(c).await;
    let app = router(state);
    assert_eq!(
        app.clone()
            .oneshot(form_upload(&test_png()))
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let initiate = Request::post("/api/upload/multipart")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"filename":"big.png","size":11}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        app.oneshot(initiate).await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(seen.load(Ordering::SeqCst), 0);
}

// One green MPEG-4 frame and 10 ms of silent PCM, with no external codecs
// required for the upload, routing or authorization tests.
const VIDEO: &[u8] = include_bytes!("testdata/frame.mp4");
const AUDIO: &[u8] = include_bytes!("testdata/silence.wav");
const SVG: &[u8] = br#"<?xml version="1.0"?><!--ok-->
<svg xmlns="http://www.w3.org/2000/svg" onload="void 0"><script>void 0</script></svg>"#;

#[tokio::test]
async fn direct_ranges_are_single_s3_reads_and_keep_cache_policy() {
    let (state, seen) = state(config()).await;
    let app = router(state);
    let full = send(&app, Request::get("/i/a.png")).await;
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(!full.headers().contains_key(header::CONTENT_RANGE));
    for (range, content_range, body) in [
        ("bytes=1-3", "bytes 1-3/5", "mag"),
        ("bytes=2-", "bytes 2-4/5", "age"),
        ("bytes=-2", "bytes 3-4/5", "ge"),
        ("bytes=-99", "bytes 0-4/5", "image"),
        ("bytes=4-90", "bytes 4-4/5", "e"),
    ] {
        let response = send(
            &app,
            Request::get("/i/a.png?download=1").header(header::RANGE, range),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let h = response.headers();
        assert_eq!(h[header::ACCEPT_RANGES], "bytes");
        assert_eq!(h[header::CONTENT_RANGE], content_range);
        assert_eq!(h[header::CONTENT_LENGTH], body.len().to_string());
        assert_eq!(
            h[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert!(h[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment"));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            body
        );
    }
    for range in [
        "bytes=1-2,3-4",
        "bytes=-0",
        "bytes=5-",
        "bytes=2-1",
        "bytes=bad",
        "bytes=-",
        "bytes=+1-3",
    ] {
        let response = send(&app, Request::get("/i/a.png").header(header::RANGE, range)).await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */5");
    }
    let duplicate = Request::get("/i/a.png")
        .header(header::RANGE, "bytes=0-1")
        .header(header::RANGE, "bytes=2-");
    assert_eq!(
        send(&app, duplicate).await.status(),
        StatusCode::RANGE_NOT_SATISFIABLE
    );
    assert_eq!(seen.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn ranges_obey_signatures_and_referers_before_s3() {
    let mut c = config();
    let signer = Signing::new(&Uuid::new_v4().to_string(), 3600).unwrap();
    c.links.signing = Some(signer.clone());
    c.links.referers = Some(Referers::new("example.org", false, None).unwrap());
    let (state, seen) = state(c).await;
    let app = router(state);
    let url = signer.sign("/i/a.png", chrono::Utc::now().timestamp() + 60);
    let range = |url: &str| Request::get(url).header(header::RANGE, "bytes=0-1");
    for request in [
        range("/i/a.png").header(header::REFERER, "https://example.org"),
        range(&url),
    ] {
        assert_eq!(send(&app, request).await.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    let allowed = send(
        &app,
        range(&url).header(header::REFERER, "https://example.org"),
    )
    .await;
    assert_eq!(allowed.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        allowed.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(seen.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn sniffing_ignores_declared_png_and_rejects_spoofed_media_before_storage() {
    let (state, seen) = state(config()).await;
    let app = router(state);
    for fake in [
        b"arbitrary data".as_slice(),
        b"\x89PNG\r\n\x1a\nnot a PNG",
        b"<html><svg/></html>",
        b"<svgx/>",
        b"<svg>",
        b"<svg xmlns='urn:wrong'/>",
        b"ID3fake",
        b"OggS",
        b"\0\0\0\x14ftypfake",
        b"%PDF-1.6",
    ] {
        let response = app.clone().oneshot(form_upload(fake)).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{fake:?}"
        );
    }
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    for (bytes, kind, mime) in [
        (test_png().as_slice(), "image", "image/png"),
        (VIDEO, "video", "video/mp4"),
        (AUDIO, "audio", "audio/wav"),
    ] {
        let receipt = json_body(app.clone().oneshot(form_upload(bytes)).await.unwrap()).await;
        let media = &receipt["media"];
        assert_eq!(media["kind"], kind);
        assert_eq!(media["content_type"], mime);
        assert!(media.get("duration").is_some());
        if kind == "image" {
            assert_eq!(media["duration"], Value::Null);
        }
        let id = media["id"].as_str().unwrap();
        let view = json_body(send(&app, Request::get(format!("/api/media/{id}"))).await).await;
        assert_eq!(view, *media);
    }
}

#[tokio::test]
async fn audio_upload_survives_thumbnail_write_failure_and_reuses_a_successful_retry() {
    let (state, seen) = state(config()).await;
    let mut unavailable = state.clone();
    unavailable.transcode = Arc::new(transcode::TranscodeQueue::new(
        catalog::JobStore::open(":memory:").unwrap(),
        Storage::new(state.config.clone(), None).unwrap(),
        state.catalog.clone(),
        state.config.clone(),
    ));
    let upload = || form_upload(include_bytes!("testdata/covered.flac"));
    let receipt = json_body(router(unavailable).oneshot(upload()).await.unwrap()).await;
    assert_eq!(receipt["media"]["kind"], "audio");
    assert!(receipt["media"].get("thumbnail_url").is_none());
    assert_eq!(seen.load(Ordering::SeqCst), 2); // original and manifest

    let app = router(state);
    for requests in [4, 5] {
        // two new manifests, one shared thumbnail
        let receipt = json_body(app.clone().oneshot(upload()).await.unwrap()).await;
        let media = &receipt["media"];
        assert_eq!(media["transcode_status"]["status"], "succeeded");
        assert!(media.get("variant_url").is_none());
        let id = media["id"].as_str().unwrap();
        assert_eq!(media["thumbnail_url"], format!("/i/{id}?thumbnail=1"));
        assert_eq!(seen.load(Ordering::SeqCst), requests);
    }
}

#[tokio::test]
async fn only_decodable_images_can_use_variants_and_watermarks() {
    let mut c = config();
    c.watermark.scope = "both".into();
    c.watermark.image_path = Some("/no/such/watermark".into());
    let (state, seen) = state(c).await;
    let app = router(state.clone());
    for (bytes, mime) in [
        (SVG, "image/svg+xml"),
        (VIDEO, "video/mp4"),
        (AUDIO, "audio/wav"),
    ] {
        let receipt = json_body(app.clone().oneshot(form_upload(bytes)).await.unwrap()).await;
        let media = &receipt["media"];
        let id = media["id"].as_str().unwrap();
        assert!(media.get("variant_url").is_none());
        assert!(media.get("thumbnail_url").is_none());
        if bytes != VIDEO {
            assert!(media.get("transcode_status").is_none());
        }
        let before = seen.load(Ordering::SeqCst);
        for path in [format!("/v/{id}"), format!("/i/{id}?w=4")] {
            assert_eq!(
                send(&app, Request::get(path)).await.status(),
                StatusCode::UNSUPPORTED_MEDIA_TYPE
            );
        }
        assert_eq!(seen.load(Ordering::SeqCst), before);
        let response = send(&app, Request::get(format!("/i/{id}.jpg"))).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], mime);
        if bytes == SVG {
            assert_eq!(media["kind"], "image");
            assert_eq!(
                response.headers()[header::X_CONTENT_TYPE_OPTIONS],
                "nosniff"
            );
            let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap();
            assert!(csp.starts_with("sandbox;") && csp.contains("default-src 'none'"));
        }
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            bytes
        );
    }
}

#[tokio::test]
async fn upload_limits_follow_sniffed_kind() {
    let mut c = config();
    c.max_upload_bytes = 1;
    c.max_video_upload_bytes = VIDEO.len() as u64;
    c.max_audio_upload_bytes = AUDIO.len() as u64 - 1;
    let (state, seen) = state(c).await;
    let app = router(state);
    for bytes in [AUDIO, SVG, test_png().as_slice()] {
        assert_eq!(
            app.clone()
                .oneshot(form_upload(bytes))
                .await
                .unwrap()
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    assert_eq!(
        app.oneshot(form_upload(VIDEO)).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn expired_multipart_cleanup_retries_failures_without_losing_live_sessions() {
    let (state, requests) = state(config()).await;
    let store = &state.catalog;
    for id in ["old", "active"] {
        store
            .add_session(
                id,
                &model::MultipartSession {
                    key: keys::staging_key(id),
                    remote_id: "test".into(),
                    meta: Metadata {
                        display_name: "test.png".into(),
                        ..Default::default()
                    },
                    size: 32,
                    chunk_size: 32,
                    sha256: None,
                },
            )
            .unwrap();
    }
    store.expire_session("old");
    assert!(store.session("old").unwrap().is_none());
    let offline = Storage::new(state.config.clone(), None).unwrap();
    multipart::cleanup(store, &offline).await.unwrap();
    assert_eq!(store.expired_sessions(("", "")).unwrap().len(), 1);
    multipart::cleanup(store, &state.storage).await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    assert!(store.expired_sessions(("", "")).unwrap().is_empty());
    assert!(store.session("active").unwrap().is_some());
}

#[tokio::test]
async fn manifest_import_is_not_repeated_on_normal_startup() {
    let (state, requests) = state(config()).await;
    recovery::run(&state.catalog, &state.storage, &state.transcode)
        .await
        .unwrap();
    let initial = requests.load(Ordering::SeqCst);
    assert!(initial > 0);
    recovery::run(&state.catalog, &state.storage, &state.transcode)
        .await
        .unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), initial);
}

#[tokio::test]
async fn gallery_batch_status_covers_shared_blobs_and_missing_jobs() {
    let (state, _) = state(config()).await;
    let mut item = state.catalog.legacy("a.png").unwrap().unwrap();
    state.transcode.enqueue_thumbnail(&item.blob).unwrap();
    item.id = Uuid::new_v4().to_string();
    item.legacy_key = None;
    state.catalog.insert(&item).unwrap();
    let other = state.catalog.legacy("source.png").unwrap().unwrap();
    let jobs = state
        .transcode
        .statuses_for(&[&item.blob.key, &item.blob.key, &other.blob.key])
        .unwrap();
    assert_eq!(jobs.len(), 1);
    let gallery = json_body(send(&router(state), Request::get("/api/media")).await).await;
    let rows = gallery["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(
            row["transcode_status"],
            json!({"status":"pending","attempts":0})
        );
    }
}

#[tokio::test]
async fn interaction_writes_share_peer_limits_across_targets_but_reads_stay_available() {
    let (state, _) = state(config()).await;
    let app = router(state);
    let id = Uuid::from_u128(2);
    let path = format!("/api/media/{id}");
    let visitor = "test-visitor-00000";
    let peer = |ip| axum::extract::ConnectInfo(std::net::SocketAddr::from(([192, 0, 2, ip], 4000)));
    let like = |ip| {
        Request::put(format!("{path}/like"))
            .header("x-visitor-token", visitor)
            .extension(peer(ip))
    };
    for _ in 0..60 {
        let result = json_body(send(&app, like(1)).await).await;
        assert_eq!(result["like_count"], 1);
    }
    assert_eq!(
        send(&app, like(1)).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(send(&app, like(2)).await.status(), StatusCode::OK);
    let post = |url| {
        Request::post(url)
            .header(header::CONTENT_TYPE, "application/json")
            .extension(peer(1))
            .body(Body::from(r#"{"body":"test"}"#))
            .unwrap()
    };
    for _ in 0..12 {
        assert_eq!(
            app.clone()
                .oneshot(post(format!("{path}/comments")))
                .await
                .unwrap()
                .status(),
            StatusCode::CREATED
        );
    }
    let limited = app
        .clone()
        .oneshot(post(format!("/api/collections/{id}/comments")))
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()[header::RETRY_AFTER], "60");
    let result = json_body(
        send(
            &app,
            Request::get(format!("{path}/comments"))
                .header("x-visitor-token", visitor)
                .extension(peer(1)),
        )
        .await,
    )
    .await;
    assert_eq!(result["liked"], true);
    assert_eq!(result["comment_count"], 12);
    assert!(!result.to_string().contains("token"));
}

mod direct_upload;
