// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

use std::io::Cursor;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use futures::StreamExt as _;
use image::{DynamicImage, ImageFormat, RgbImage};
use tempfile::TempDir;
use tower::ServiceExt as _;

use super::*;
use crate::config::ConfigHandle;
use crate::uploads::{UPLOADS_BUDGET_BYTES, UploadStore};
use crate::web::test_sessions::{OneSession, SESSION_COOKIE};

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn encoded(format: ImageFormat) -> Vec<u8> {
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(RgbImage::new(8, 8))
        .write_to(&mut Cursor::new(&mut bytes), format)
        .expect("BUG: an in-memory image encodes");
    bytes
}

fn put_request(
    hash: &str,
    content_type: &str,
    cookie: Option<&str>,
    body: Vec<u8>,
) -> Request<Body> {
    let mut request = Request::put(format!("/api/uploads/{hash}?format=image"))
        .header(header::CONTENT_TYPE, content_type);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    request.body(Body::from(body)).expect("BUG: static request")
}

fn get_request(hash: &str) -> Request<Body> {
    Request::get(format!("/api/uploads/{hash}"))
        .header(header::COOKIE, SESSION_COOKIE)
        .body(Body::empty())
        .expect("BUG: static request")
}

async fn send(
    store: Arc<UploadStore>,
    sessions: Arc<OneSession>,
    request: Request<Body>,
) -> (StatusCode, HeaderMap, Bytes) {
    let temp = TempDir::new().expect("BUG: temp dir");
    let config = Arc::new(tokio::sync::RwLock::new(
        ConfigHandle::init(
            temp.path().join("bmc-config.json"),
            50,
            50,
            50,
            50,
            bmc_platform::Product::Bmc100,
        )
        .await
        .0,
    ));
    let response = router(sessions, Arc::new(UploadCollector::new(store, config)))
        .oneshot(request)
        .await
        .expect("BUG: the router is infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("BUG: in-memory body");
    (status, headers, body)
}

fn reason(body: &Bytes) -> String {
    let json: serde_json::Value = serde_json::from_slice(body).expect("a refusal is JSON");
    json["reason"]
        .as_str()
        .expect("a refusal names its reason")
        .to_owned()
}

fn store(dir: &TempDir, budget_bytes: u64) -> Arc<UploadStore> {
    Arc::new(UploadStore::new(dir.path().to_path_buf(), budget_bytes))
}

#[tokio::test]
async fn an_uploaded_picture_is_served_back_for_its_thumbnail() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store(&dir, UPLOADS_BUDGET_BYTES);
    let picture = encoded(ImageFormat::Jpeg);

    let (put, _, _) = send(
        store.clone(),
        OneSession::locked(),
        put_request(HASH, "image/jpeg", Some(SESSION_COOKIE), picture.clone()),
    )
    .await;
    let (get, headers, body) = send(store, OneSession::locked(), get_request(HASH)).await;

    assert_eq!(put, StatusCode::NO_CONTENT);
    assert_eq!(get, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(
        headers[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff",
        "a browser must not sniff an upload into markup"
    );
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "sandbox",
        "an upload opened as a page must run no script"
    );
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .expect("BUG: an ASCII header")
            .starts_with("private"),
        "a picture behind a session must stay out of shared caches"
    );
    assert_eq!(body, picture);
}

#[tokio::test]
async fn an_upload_without_a_session_is_refused_and_stores_nothing() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store(&dir, UPLOADS_BUDGET_BYTES);

    let (status, _, _) = send(
        store.clone(),
        OneSession::locked(),
        put_request(HASH, "image/jpeg", None, encoded(ImageFormat::Jpeg)),
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
}

#[tokio::test]
async fn a_name_that_is_not_a_hash_never_reaches_the_file_system() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store(&dir, UPLOADS_BUDGET_BYTES);

    for name in ["..%2Fconfig.json", &HASH.to_uppercase(), HASH.split_at(1).1] {
        let (status, _, body) = send(
            store.clone(),
            OneSession::locked(),
            put_request(
                name,
                "image/jpeg",
                Some(SESSION_COOKIE),
                encoded(ImageFormat::Jpeg),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(reason(&body), "bad_hash", "{name}");
    }
    assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
}

#[tokio::test]
async fn a_body_that_is_not_the_formats_media_type_is_refused_as_unsupported() {
    let dir = TempDir::new().expect("BUG: temp dir");

    let (status, _, body) = send(
        store(&dir, UPLOADS_BUDGET_BYTES),
        OneSession::locked(),
        put_request(
            HASH,
            "image/png",
            Some(SESSION_COOKIE),
            encoded(ImageFormat::Png),
        ),
    )
    .await;

    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(reason(&body), "unsupported");
}

#[tokio::test]
async fn a_full_budget_is_refused_as_no_space() {
    let dir = TempDir::new().expect("BUG: temp dir");

    let (status, _, body) = send(
        store(&dir, 1),
        OneSession::locked(),
        put_request(
            HASH,
            "image/jpeg",
            Some(SESSION_COOKIE),
            encoded(ImageFormat::Jpeg),
        ),
    )
    .await;

    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(reason(&body), "no_space");
}

#[tokio::test]
async fn a_picture_never_uploaded_is_not_found() {
    let dir = TempDir::new().expect("BUG: temp dir");

    let (status, _, _) = send(
        store(&dir, UPLOADS_BUDGET_BYTES),
        OneSession::locked(),
        get_request(HASH),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_thumbnail_without_a_session_is_refused() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store(&dir, UPLOADS_BUDGET_BYTES);
    send(
        store.clone(),
        OneSession::locked(),
        put_request(
            HASH,
            "image/jpeg",
            Some(SESSION_COOKIE),
            encoded(ImageFormat::Jpeg),
        ),
    )
    .await;
    let request = Request::get(format!("/api/uploads/{HASH}"))
        .body(Body::empty())
        .expect("BUG: static request");

    let (status, _, body) = send(store, OneSession::locked(), request).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.is_empty(), "a refused read must not leak the picture");
}

const CHUNK_BYTES: usize = 64 * 1024;

fn streamed_put(body: Body) -> Request<Body> {
    Request::put(format!("/api/uploads/{HASH}?format=image"))
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::COOKIE, SESSION_COOKIE)
        .body(body)
        .expect("BUG: static request")
}

fn endless_put() -> Request<Body> {
    let chunk = Bytes::from(vec![0; CHUNK_BYTES]);
    streamed_put(Body::from_stream(futures::stream::repeat_with(move || {
        Ok::<_, std::convert::Infallible>(chunk.clone())
    })))
}

/// A store already holding the picture [`HASH`] names.
async fn holding_the_picture(dir: &TempDir) -> Arc<UploadStore> {
    let store = store(dir, UPLOADS_BUDGET_BYTES);
    let (status, _, _) = send(
        store.clone(),
        OneSession::locked(),
        put_request(
            HASH,
            "image/jpeg",
            Some(SESSION_COOKIE),
            encoded(ImageFormat::Jpeg),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the first upload must store"
    );
    store
}

#[tokio::test]
async fn an_endless_body_is_refused_once_it_crosses_the_cap() {
    let dir = TempDir::new().expect("BUG: temp dir");

    let (status, _, body) = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        send(
            store(&dir, UPLOADS_BUDGET_BYTES),
            OneSession::locked(),
            endless_put(),
        ),
    )
    .await
    .expect("the body must be cut off at the cap, not read to its end");

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reason(&body), "too_large");
}

#[tokio::test]
async fn a_picture_the_device_holds_is_answered_once_its_body_is_read() {
    const CHUNKS: usize = 8;
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = holding_the_picture(&dir).await;
    let chunks_read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&chunks_read);
    let body = futures::stream::iter(0..CHUNKS).map(move |_| {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok::<_, std::convert::Infallible>(Bytes::from(vec![0; CHUNK_BYTES]))
    });

    let (status, _, _) = send(
        store,
        OneSession::locked(),
        streamed_put(Body::from_stream(body)),
    )
    .await;

    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        chunks_read.load(std::sync::atomic::Ordering::Relaxed),
        CHUNKS,
        "hyper resets a connection whose body is left unread, which can lose the answer"
    );
}

#[tokio::test]
async fn an_endless_body_for_a_picture_the_device_holds_is_cut_off_at_the_cap() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = holding_the_picture(&dir).await;

    let (status, _, body) = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        send(store, OneSession::locked(), endless_put()),
    )
    .await
    .expect("reading the body of a held picture must stop at the cap");

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reason(&body), "too_large");
}
