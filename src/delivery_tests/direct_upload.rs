use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

#[derive(Clone, Copy)]
enum Object {
    Valid,
    WrongLength,
    WrongChecksum,
    MissingChecksum,
    BadHeader,
}

type Operations = Arc<Mutex<Vec<String>>>;

async fn direct_state(object: Object, config: AppConfig) -> (AppState, Operations) {
    let (mut state, _) = state(config).await;
    let ops = Operations::default();
    let log = ops.clone();
    let endpoint = listen(Router::new().fallback(move |request: Request<Body>| {
        let log = log.clone();
        async move {
            let mut png = test_png();
            let checksum = STANDARD.encode(Sha256::digest(&png));
            let path = request.uri().path();
            let method = request.method();
            let op = if path.starts_with("/pictures/_media/") {
                format!("manifest {method}")
            } else {
                format!("{method} {path}")
            };
            log.lock().unwrap().push(op);
            match *method {
                Method::HEAD => {
                    assert_eq!(request.headers()["x-amz-checksum-mode"], "ENABLED");
                    let mut head = Response::builder()
                        .header(header::CONTENT_TYPE, "image/png")
                        .header(
                            header::CONTENT_LENGTH,
                            png.len() + usize::from(matches!(object, Object::WrongLength)),
                        );
                    if !matches!(object, Object::MissingChecksum) {
                        head = head.header(
                            "x-amz-checksum-sha256",
                            if matches!(object, Object::WrongChecksum) {
                                STANDARD.encode([0; 32])
                            } else {
                                checksum
                            },
                        );
                    }
                    head.body(Body::empty()).unwrap()
                }
                Method::GET => {
                    assert_eq!(request.headers()[header::RANGE], "bytes=0-31");
                    if matches!(object, Object::BadHeader) {
                        png[..32].fill(0);
                    }
                    Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::LAST_MODIFIED, "Tue, 15 Nov 1994 12:45:26 GMT")
                        .header(header::ETAG, r#""etag""#)
                        .header(header::CONTENT_RANGE, format!("bytes 0-31/{}", png.len()))
                        .body(Body::from(png[..32].to_vec()))
                        .unwrap()
                }
                Method::PUT => ([(header::ETAG, r#""etag""#)], "").into_response(),
                Method::DELETE => StatusCode::NO_CONTENT.into_response(),
                _ => StatusCode::BAD_REQUEST.into_response(),
            }
        }
    }))
    .await;
    let c = Arc::make_mut(&mut state.config);
    c.endpoint = Some(endpoint.clone());
    state.storage = loopback_storage(state.config.clone(), endpoint);
    (state, ops)
}

fn spec() -> Value {
    let bytes = test_png();
    json!({"display_name":"direct.png","content_type":"image/png","size":bytes.len(),"sha256":model::digest(&bytes)})
}

async fn post(app: &Router, path: &str, body: Value, status: StatusCode) -> Value {
    let req = Request::post(format!("/api/upload/{path}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    json_response(response, status).await
}

async fn prepare(app: &Router) -> String {
    let ticket = post(app, "prepare", spec(), StatusCode::OK).await;
    let put = &ticket["puts"][0];
    let url = url::Url::parse(put["url"].as_str().unwrap()).unwrap();
    assert_eq!(
        url.path(),
        format!("/pictures/blobs/{}", model::digest(&test_png()))
    );
    let params = url
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(
        params["X-Amz-SignedHeaders"],
        "content-length;content-type;host;if-none-match;x-amz-checksum-sha256"
    );
    assert_eq!(params["X-Amz-Expires"], "900");
    assert_eq!(
        put["headers"]["x-amz-checksum-sha256"],
        STANDARD.encode(Sha256::digest(test_png()))
    );
    assert!(put["headers"].get("content-length").is_none());
    ticket["upload_id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn prepare_finalize_and_instant_reuse_never_fetch_the_original() {
    let (state, ops) = direct_state(Object::Valid, config()).await;
    let app = router(state.clone());
    let id = prepare(&app).await;
    assert!(ops.lock().unwrap().is_empty());
    let body = json!({"upload_id":id});
    let first = post(&app, "finalize", body.clone(), StatusCode::OK).await;
    assert_eq!(first["media"]["width"], 2);
    assert_eq!(first["media"]["height"], 2);
    post(&app, "finalize", body, StatusCode::NOT_FOUND).await;
    let second = post(&app, "prepare", spec(), StatusCode::OK).await;
    assert!(second.get("puts").is_none());
    assert_ne!(first["media"]["id"], second["receipt"]["media"]["id"]);
    assert_ne!(
        first["management_token"],
        second["receipt"]["management_token"]
    );
    let key = keys::direct_key(&model::digest(&test_png()));
    assert!(state.transcode.status_for(&key).unwrap().is_none());
    assert_eq!(
        *ops.lock().unwrap(),
        vec![
            format!("HEAD /pictures/{key}"),
            format!("GET /pictures/{key}"),
            "manifest PUT".into(),
            "manifest PUT".into()
        ]
    );
}

#[tokio::test]
async fn invalid_head_or_sniff_removes_the_unpublished_object() {
    for object in [
        Object::WrongLength,
        Object::WrongChecksum,
        Object::MissingChecksum,
        Object::BadHeader,
    ] {
        let (state, ops) = direct_state(object, config()).await;
        let app = router(state.clone());
        let id = prepare(&app).await;
        let status = if matches!(object, Object::BadHeader) {
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        } else {
            StatusCode::BAD_REQUEST
        };
        post(&app, "finalize", json!({"upload_id":id}), status).await;
        let hash = model::digest(&test_png());
        assert!(state.catalog.blob(&hash).unwrap().is_none());
        assert!(state.catalog.direct(&id).unwrap().is_none());
        let log = ops.lock().unwrap();
        assert_eq!(
            log.last().unwrap(),
            &format!("DELETE /pictures/blobs/{hash}")
        );
        assert_eq!(
            log.len(),
            if matches!(object, Object::BadHeader) {
                3
            } else {
                2
            }
        );
    }
}

#[tokio::test]
async fn quota_is_reserved_before_signing_and_expiry_sweeps_orphans_only() {
    let mut c = config();
    c.direct_quota_bytes = test_png().len() as u64;
    let (state, ops) = direct_state(Object::Valid, c).await;
    let app = router(state.clone());
    let mut invalid = spec();
    invalid["sha256"] = json!("../not-a-digest");
    post(&app, "prepare", invalid, StatusCode::BAD_REQUEST).await;
    let id = prepare(&app).await;
    post(&app, "prepare", spec(), StatusCode::TOO_MANY_REQUESTS).await;
    let ticket = state.catalog.direct(&id).unwrap().unwrap();
    state.catalog.update_direct(&id, &ticket, 0).unwrap();
    direct::cleanup(&state.catalog, &state.storage)
        .await
        .unwrap();
    assert!(state.catalog.expired_direct("").unwrap().is_empty());
    assert_eq!(
        *ops.lock().unwrap(),
        [format!("DELETE /pictures/{}", ticket.blob.key)]
    );
    let id = prepare(&app).await;
    post(&app, "finalize", json!({"upload_id":id}), StatusCode::OK).await;
    state.catalog.update_direct(&id, &ticket, 0).unwrap();
    ops.lock().unwrap().clear();
    direct::cleanup(&state.catalog, &state.storage)
        .await
        .unwrap();
    assert!(ops.lock().unwrap().is_empty());
    assert!(state.catalog.source(&ticket.blob.key).unwrap().is_some());
}

#[tokio::test]
async fn disabled_direct_upload_keeps_the_form_transport_working() {
    let mut c = config();
    c.direct_upload = false;
    let (state, ops) = direct_state(Object::Valid, c).await;
    let app = router(state);
    post(&app, "prepare", spec(), StatusCode::NOT_FOUND).await;
    post(
        &app,
        "finalize",
        json!({"upload_id":"x"}),
        StatusCode::NOT_FOUND,
    )
    .await;
    assert!(ops.lock().unwrap().is_empty());
    let mut form =
        b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\n\r\n"
            .to_vec();
    form.extend(test_png());
    form.extend(b"\r\n--test--\r\n");
    let req = Request::post("/api/upload")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=test")
        .body(Body::from(form))
        .unwrap();
    let result = json_body(app.oneshot(req).await.unwrap()).await;
    assert_eq!(result["media"]["content_type"], "image/png");
    assert!(ops.lock().unwrap()[0].starts_with("PUT /pictures/_blobs/"));
}
