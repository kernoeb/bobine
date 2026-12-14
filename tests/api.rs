// Tests may panic: a failed unwrap is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Method, Request, StatusCode, header};
use bobine::{AppState, Clock, Config, Db, router};
use http_body_util::BodyExt;
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

const START: i64 = 1_800_000_000;
const MAX_SIZE: usize = 1024;
/// A valid read token: 32 bytes in base64url without padding.
const TOKEN: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
const OTHER_TOKEN: &str = "CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg";

struct TestApp {
    app: Router,
    db: Db,
    clock: Clock,
    now: Arc<AtomicI64>,
    dir: TempDir,
}

/// A config for tests: small size, no rate limits, no storage cap.
fn test_config(dir: &std::path::Path) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        data: dir.to_path_buf(),
        max_size: MAX_SIZE,
        max_storage: 0,
        create_rate: 0,
        request_rate: 0,
        ..Config::default()
    }
}

fn test_app(allow_never: bool) -> TestApp {
    test_app_with(|c| c.allow_never = allow_never)
}

fn test_app_with(change: impl FnOnce(&mut Config)) -> TestApp {
    let dir = TempDir::new_in(scratch()).unwrap();
    let mut config = test_config(dir.path());
    change(&mut config);
    let now = Arc::new(AtomicI64::new(START));
    let clock_now = now.clone();
    let clock: Clock = Arc::new(move || clock_now.load(Ordering::SeqCst));
    let db = Db::open(&config.data).unwrap();
    TestApp {
        app: router(AppState::new(db.clone(), clock.clone(), &config)),
        db,
        clock,
        now,
        dir,
    }
}

fn fixture_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dist")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixture_dir().join(name)).unwrap()
}

fn scratch() -> std::path::PathBuf {
    std::env::var_os("BOBINE_TEST_TMP").map_or_else(std::env::temp_dir, Into::into)
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Bytes) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, body)
}

/// GET with the right read token; pages and assets ignore it.
async fn get(app: &Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Bytes) {
    get_with(app, uri, Some(TOKEN)).await
}

async fn get_with(
    app: &Router,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Bytes) {
    let mut req = Request::get(uri);
    if let Some(t) = token {
        req = req.header("X-Read-Token", t);
    }
    send(app, req.body(Body::empty()).unwrap()).await
}

async fn create(app: &Router, query: &str, body: &[u8]) -> (StatusCode, Value) {
    create_with(app, query, body, Some(TOKEN)).await
}

async fn create_with(
    app: &Router,
    query: &str,
    body: &[u8],
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::post(format!("/api/pastes?{query}"))
        .header(header::CONTENT_TYPE, "application/octet-stream");
    if let Some(t) = token {
        req = req.header("X-Read-Token", t);
    }
    let req = req.body(Body::from(body.to_vec())).unwrap();
    let (status, _, body) = send(app, req).await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// Creates and confirms a paste, as the page does.
async fn create_ok(app: &Router, query: &str, body: &[u8]) -> (String, String) {
    let (id, token) = create_pending(app, query, body).await;
    assert_eq!(
        confirm(app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    (id, token)
}

async fn create_pending(app: &Router, query: &str, body: &[u8]) -> (String, String) {
    let (status, json) = create(app, query, body).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    (
        json["id"].as_str().unwrap().to_owned(),
        json["delete_token"].as_str().unwrap().to_owned(),
    )
}

async fn confirm(app: &Router, id: &str, token: Option<&str>) -> StatusCode {
    let mut req = Request::post(format!("/api/pastes/{id}/confirm"));
    if let Some(t) = token {
        req = req.header("X-Delete-Token", t);
    }
    send(app, req.body(Body::empty()).unwrap()).await.0
}

async fn delete(app: &Router, id: &str, token: Option<&str>) -> StatusCode {
    let mut req = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/pastes/{id}"));
    if let Some(t) = token {
        req = req.header("X-Delete-Token", t);
    }
    send(app, req.body(Body::empty()).unwrap()).await.0
}

#[tokio::test]
async fn create_then_read() {
    let t = test_app(true);
    let (status, json) = create(&t.app, "expires=3600&burn=0", b"secret bytes").await;
    assert_eq!(status, StatusCode::CREATED);
    let id = json["id"].as_str().unwrap();
    assert_eq!(id.len(), 10);
    assert!(id.bytes().all(|b| b.is_ascii_alphanumeric()));
    let token = json["delete_token"].as_str().unwrap();
    assert_eq!(
        confirm(&t.app, id, Some(token)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(token.len(), 43);
    assert!(
        token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert_eq!(json["expires_at"], START + 3600);

    let (status, headers, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(&body[..], b"secret bytes");

    // A normal paste can be read again.
    let (status, _, _) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn never_expires_gives_null() {
    let t = test_app(true);
    let (status, json) = create(&t.app, "expires=0", b"x").await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(json["expires_at"].is_null());

    let t = test_app(false);
    let (status, json) = create(&t.app, "expires=0", b"x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json["error"].is_string());
}

#[tokio::test]
async fn meta_does_not_delete() {
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=86400&burn=1", b"12345").await;
    for _ in 0..3 {
        let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
        assert_eq!(status, StatusCode::OK);
        let m: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(m["size"], 5);
        assert_eq!(m["burn"], true);
        assert_eq!(m["created_at"], START);
        assert_eq!(m["expires_at"], START + 86400);
    }
    let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"12345");
}

#[tokio::test]
async fn burn_deletes_on_first_read() {
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=3600&burn=1", b"once").await;
    let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"once");
    let (status, _, _) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_burn_reads_give_one_winner() {
    let t = test_app(true);
    for _ in 0..20 {
        let (id, _) = create_ok(&t.app, "expires=3600&burn=1", b"race").await;
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                let app = t.app.clone();
                let uri = format!("/api/pastes/{id}");
                tokio::spawn(async move { get(&app, &uri).await.0 })
            })
            .collect();
        let mut ok = 0;
        for task in tasks {
            match task.await.unwrap() {
                StatusCode::OK => ok += 1,
                StatusCode::NOT_FOUND => {}
                other => panic!("unexpected status {other}"),
            }
        }
        assert_eq!(ok, 1);
    }
}

#[tokio::test]
async fn expired_paste_is_404_before_cleanup() {
    let t = test_app(true);
    let (id, token) = create_ok(&t.app, "expires=3600", b"soon gone").await;
    t.now.store(START + 3599, Ordering::SeqCst);
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::OK
    );
    t.now.store(START + 3600, Ordering::SeqCst);
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}/meta")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete(&t.app, &id, Some(&token)).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn invalid_create_input_is_400() {
    let t = test_app(true);
    for q in [
        "expires=60",
        "expires=abc",
        "expires=",
        "burn=1",
        "",
        "expires=3600&burn=yes",
    ] {
        let (status, json) = create(&t.app, q, b"x").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "query {q:?}");
        assert!(json["error"].is_string());
    }
    let (status, _) = create(&t.app, "expires=3600", b"").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn oversize_body_is_413() {
    let t = test_app(true);
    let (status, json) = create(&t.app, "expires=3600", &vec![7u8; MAX_SIZE + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(json["error"].is_string());
    let (status, _) = create(&t.app, "expires=3600", &vec![7u8; MAX_SIZE]).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn delete_needs_the_right_token() {
    let t = test_app(true);
    let (id, token) = create_ok(&t.app, "expires=3600", b"delete me").await;
    assert_eq!(delete(&t.app, &id, None).await, StatusCode::NOT_FOUND);
    assert_eq!(
        delete(&t.app, &id, Some("wrong")).await,
        StatusCode::NOT_FOUND
    );
    let (_, other_token) = create_ok(&t.app, "expires=3600", b"other").await;
    assert_eq!(
        delete(&t.app, &id, Some(&other_token)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete(&t.app, &id, Some(&token)).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn unknown_or_bad_ids_are_404() {
    let t = test_app(true);
    for uri in [
        "/api/pastes/AAAAAAAAAA",
        "/api/pastes/short",
        "/api/pastes/AAAAAAAAAA/meta",
    ] {
        let (status, _, body) = get(&t.app, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].is_string());
    }
}

#[tokio::test]
async fn security_headers_on_every_response() {
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=3600", b"x").await;
    for uri in [
        "/".to_owned(),
        "/health".to_owned(),
        "/assets/logo.svg".to_owned(),
        "/assets/nope.js".to_owned(),
        format!("/api/pastes/{id}"),
        format!("/api/pastes/{id}/meta"),
        "/api/pastes/AAAAAAAAAA".to_owned(),
        "/no/such/route".to_owned(),
    ] {
        let (_, h, _) = get(&t.app, &uri).await;
        let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(
            csp.starts_with("default-src 'none'; script-src 'self';"),
            "{uri}"
        );
        assert!(csp.ends_with("trusted-types bobine dompurify"), "{uri}");
        assert_eq!(h[header::REFERRER_POLICY], "no-referrer", "{uri}");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{uri}");
        if uri.starts_with("/api/") {
            assert_eq!(h[header::CACHE_CONTROL], "no-store", "{uri}");
        }
    }
    // The 413 path skips the handler body, so check it too.
    let req = Request::post("/api/pastes?expires=3600")
        .header("X-Read-Token", TOKEN)
        .body(Body::from(vec![0u8; MAX_SIZE + 10]))
        .unwrap();
    let (status, h, _) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    assert_eq!(h[header::REFERRER_POLICY], "no-referrer");
}

#[tokio::test]
async fn page_routes_serve_the_same_html() {
    let t = test_app(true);
    let root = get(&t.app, "/").await;
    let paste = get(&t.app, "/abc123XYZ0").await;
    assert_eq!(root.0, paste.0);
    assert_eq!(root.2, paste.2);
    assert_eq!(root.0, StatusCode::OK);
    assert_eq!(root.1[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(&root.2[..], &fixture("index.html")[..]);
    // Paths that are not a valid id are not the page.
    assert_eq!(get(&t.app, "/nope.ico").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&t.app, "/abc123XYZ").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn assets_are_served_with_content_type() {
    let t = test_app(true);
    // Every embedded file, subfolders included, is served as is.
    // Tests embed the fixture in tests/fixtures/dist/.
    let ui = fixture_dir();
    let mut dirs = vec![ui.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            let rel = p
                .strip_prefix(&ui)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext == "br" || ext == "gz" {
                let (status, _, _) = get(&t.app, &format!("/assets/{rel}")).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{rel}");
                continue;
            }
            let (status, h, body) = get(&t.app, &format!("/assets/{rel}")).await;
            assert_eq!(status, StatusCode::OK, "{rel}");
            assert_eq!(&body[..], std::fs::read(&p).unwrap(), "{rel}");
            assert_eq!(h[header::VARY], "accept-encoding", "{rel}");
            let ct = h[header::CONTENT_TYPE].to_str().unwrap();
            match ext {
                "svg" => assert_eq!(ct, "image/svg+xml", "{rel}"),
                "js" => assert_eq!(ct, "text/javascript; charset=utf-8", "{rel}"),
                "css" => assert_eq!(ct, "text/css; charset=utf-8", "{rel}"),
                _ => {}
            }
            // With a dist/ build, the Brotli copy is what a browser gets.
            let br = p.with_file_name(format!("{}.br", p.file_name().unwrap().to_str().unwrap()));
            if br.is_file() {
                let req = Request::get(format!("/assets/{rel}"))
                    .header(header::ACCEPT_ENCODING, "gzip, deflate, br")
                    .body(Body::empty())
                    .unwrap();
                let (status, h, body) = send(&t.app, req).await;
                assert_eq!(status, StatusCode::OK, "{rel}");
                assert_eq!(h[header::CONTENT_ENCODING], "br", "{rel}");
                assert_eq!(&body[..], std::fs::read(&br).unwrap(), "{rel}");
            }
        }
    }

    // Compressed copies are never served under their own name.
    for uri in [
        "/assets/app-a1b2c3d4.js.br",
        "/assets/app-a1b2c3d4.js.gz",
        "/assets/index.html.br",
    ] {
        assert_eq!(get(&t.app, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
    assert_eq!(
        get(&t.app, "/assets/nope.js").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&t.app, "/assets/vendor/nope.js").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&t.app, "/assets/../Cargo.toml").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn health_is_ok() {
    let t = test_app(true);
    let (status, _, body) = get(&t.app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"ok");
}

#[tokio::test]
async fn config_reports_the_settings() {
    // MAX_SIZE is 1024, not the 10 MiB default.
    for allow_never in [false, true] {
        let t = test_app(allow_never);
        let (status, h, body) = get(&t.app, "/api/config").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(h[header::CONTENT_TYPE], "application/json");
        assert_eq!(h[header::CACHE_CONTROL], "no-store");
        assert_eq!(h[header::REFERRER_POLICY], "no-referrer");
        assert!(h.contains_key(header::CONTENT_SECURITY_POLICY));
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "max_size": MAX_SIZE,
                "allow_never": allow_never,
                "create_token_required": false,
            })
        );
    }
}

#[test]
fn test_tokens_are_valid() {
    use base64::Engine;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    assert_eq!(engine.decode(TOKEN).unwrap(), [7u8; 32]);
    assert_eq!(engine.decode(OTHER_TOKEN).unwrap(), [8u8; 32]);
}

#[tokio::test]
async fn create_needs_a_valid_read_token() {
    let t = test_app(true);
    let bad = [
        None,
        Some(""),
        Some("short"),
        // 43 chars, but not base64url.
        Some("!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!"),
        // Padded form of a 32-byte value.
        Some("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="),
        // 43 chars whose last char sets bits outside the 32 bytes.
        Some("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwd"),
    ];
    for token in bad {
        let (status, json) = create_with(&t.app, "expires=3600", b"x", token).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{token:?}");
        assert!(json["error"].is_string());
    }
}

#[tokio::test]
async fn meta_and_read_need_the_read_token() {
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=3600", b"guarded").await;
    let (_, _, missing_body) = get(&t.app, "/api/pastes/AAAAAAAAAA").await;
    for uri in [
        format!("/api/pastes/{id}"),
        format!("/api/pastes/{id}/meta"),
    ] {
        for token in [None, Some("short"), Some(OTHER_TOKEN)] {
            let (status, h, body) = get_with(&t.app, &uri, token).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri} {token:?}");
            // Same answer as a paste that does not exist.
            assert_eq!(body, missing_body, "{uri} {token:?}");
            assert_eq!(h[header::CACHE_CONTROL], "no-store");
        }
        assert_eq!(get_with(&t.app, &uri, Some(TOKEN)).await.0, StatusCode::OK);
    }
}

#[tokio::test]
async fn wrong_token_does_not_delete_a_burn_paste() {
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=3600&burn=1", b"burn me once").await;
    let uri = format!("/api/pastes/{id}");
    for token in [None, Some(OTHER_TOKEN), Some(OTHER_TOKEN)] {
        assert_eq!(get_with(&t.app, &uri, token).await.0, StatusCode::NOT_FOUND);
        let meta = format!("{uri}/meta");
        assert_eq!(
            get_with(&t.app, &meta, token).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let (status, _, body) = get_with(&t.app, &uri, Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"burn me once");
    assert_eq!(
        get_with(&t.app, &uri, Some(TOKEN)).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn old_database_is_migrated() {
    let dir = TempDir::new_in(scratch()).unwrap();
    {
        // The schema before read tokens, with one paste in it.
        let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE pastes (
                 id TEXT PRIMARY KEY NOT NULL,
                 data BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 burn INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 expires_at INTEGER,
                 token_hash BLOB NOT NULL
             );
             INSERT INTO pastes VALUES ('OldPaste01', x'0102', 2, 0, 1800000000, NULL, x'00');",
        )
        .unwrap();
    }
    let config = test_config(dir.path());
    let db = Db::open(&config.data).unwrap();
    let app = router(AppState::new(db, Arc::new(|| START), &config));

    // The old paste had no read token, so it is gone.
    assert_eq!(
        get(&app, "/api/pastes/OldPaste01").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_with(&app, "/api/pastes/OldPaste01", None).await.0,
        StatusCode::NOT_FOUND
    );
    let (id, _) = create_ok(&app, "expires=0", b"new").await;
    assert_eq!(
        get(&app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::OK
    );

    let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM pastes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 3);
    drop(conn);
    // Opening again is a no-op.
    Db::open(&config.data).unwrap();
}

/// Sends `req` as if it came from `ip` over a socket.
async fn send_from(
    app: &Router,
    ip: &str,
    mut req: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Bytes) {
    let addr = std::net::SocketAddr::new(ip.parse().unwrap(), 40000);
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(addr));
    send(app, req).await
}

fn get_req(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header("X-Read-Token", TOKEN)
        .body(Body::empty())
        .unwrap()
}

fn create_req(query: &str, body: &[u8], create_token: Option<&str>) -> Request<Body> {
    let mut req = Request::post(format!("/api/pastes?{query}")).header("X-Read-Token", TOKEN);
    if let Some(t) = create_token {
        req = req.header("X-Create-Token", t);
    }
    req.body(Body::from(body.to_vec())).unwrap()
}

fn usage(t: &TestApp) -> i64 {
    let conn = rusqlite::Connection::open(t.dir.path().join("bobine.db")).unwrap();
    let (bytes, sum): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT bytes FROM usage), (SELECT COALESCE(SUM(size), 0) FROM pastes)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(bytes, sum, "the usage row drifted from the real total");
    bytes
}

#[tokio::test]
async fn root_files_are_served_with_their_types() {
    let t = test_app(true);
    let cases = [
        ("/favicon.ico", "image/x-icon", "favicon.ico"),
        ("/apple-touch-icon.png", "image/png", "apple-touch-icon.png"),
        (
            "/manifest.webmanifest",
            "application/manifest+json",
            "manifest.webmanifest",
        ),
        ("/robots.txt", "text/plain; charset=utf-8", "robots.txt"),
        ("/llms.txt", "text/plain; charset=utf-8", "llms.txt"),
    ];
    for (uri, ct, file) in cases {
        let (status, h, body) = get(&t.app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(h[header::CONTENT_TYPE], ct, "{uri}");
        assert_eq!(h[header::CACHE_CONTROL], "public, max-age=300", "{uri}");
        assert_eq!(&body[..], &fixture(file)[..], "{uri}");
        assert!(!h.contains_key("x-robots-tag"), "{uri}");
    }
    // Negotiation works as for assets.
    for (accept, enc, file) in [
        ("br, gzip", "br", "robots.txt.br"),
        ("gzip", "gzip", "robots.txt.gz"),
    ] {
        let req = Request::get("/robots.txt")
            .header(header::ACCEPT_ENCODING, accept)
            .body(Body::empty())
            .unwrap();
        let (status, h, body) = send(&t.app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(h[header::CONTENT_ENCODING], enc);
        assert_eq!(&body[..], &fixture(file)[..]);
    }
    // A file without compressed copies is sent as is.
    let req = Request::get("/favicon.ico")
        .header(header::ACCEPT_ENCODING, "br, gzip")
        .body(Body::empty())
        .unwrap();
    let (_, h, _) = send(&t.app, req).await;
    assert!(!h.contains_key(header::CONTENT_ENCODING));
    let robots = String::from_utf8(fixture("robots.txt")).unwrap();
    assert!(robots.contains("Disallow: /"));
    let (_, h, body) = get(&t.app, "/llms.txt").await;
    assert_eq!(h[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    assert!(
        String::from_utf8(body.to_vec())
            .unwrap()
            .starts_with("# Bobine")
    );
}

#[tokio::test]
async fn config_reports_create_token_required() {
    let t = test_app_with(|c| c.create_token = Some("s3cret".into()));
    let (_, _, body) = get(&t.app, "/api/config").await;
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["create_token_required"], true);
}

#[tokio::test]
async fn create_token_is_checked_when_set() {
    let t = test_app_with(|c| c.create_token = Some("correct horse".into()));
    for token in [
        None,
        Some(""),
        Some("correct hors"),
        Some("correct horsf"),
        Some("correct horse "),
        Some("x"),
    ] {
        let req = create_req("expires=3600", b"x", token);
        let (status, h, body) = send(&t.app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{token:?}");
        assert_eq!(h[header::CACHE_CONTROL], "no-store");
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].is_string());
    }
    // 401 comes before a bad query, a bad read token and a large body.
    let bad = [
        create_req("expires=60", b"x", Some("wrong")),
        Request::post("/api/pastes?expires=3600")
            .header("X-Create-Token", "wrong")
            .body(Body::from("x"))
            .unwrap(),
        create_req("expires=3600", &vec![1u8; MAX_SIZE + 1], Some("wrong")),
    ];
    for req in bad {
        assert_eq!(send(&t.app, req).await.0, StatusCode::UNAUTHORIZED);
    }
    let req = create_req("expires=3600", b"ok", Some("correct horse"));
    let (status, _, body) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    let json: Value = serde_json::from_slice(&body).unwrap();
    // Reading never needs the create token.
    let id = json["id"].as_str().unwrap();
    let token = json["delete_token"].as_str().unwrap();
    assert_eq!(
        confirm(&t.app, id, Some(token)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn create_token_is_not_needed_when_unset() {
    let t = test_app(true);
    for token in [None, Some("anything")] {
        let req = create_req("expires=3600", b"x", token);
        assert_eq!(send(&t.app, req).await.0, StatusCode::CREATED, "{token:?}");
    }
}

#[tokio::test]
async fn protected_flag_round_trips() {
    let t = test_app(true);
    for (query, want) in [
        ("expires=3600&protected=1", true),
        ("expires=3600&protected=0", false),
        ("expires=3600", false),
    ] {
        let (id, _) = create_ok(&t.app, query, b"p").await;
        let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
        assert_eq!(status, StatusCode::OK);
        let m: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(m["protected"], want, "{query}");
    }
    for query in ["expires=3600&protected=2", "expires=3600&protected="] {
        assert_eq!(create(&t.app, query, b"p").await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn request_rate_gives_429_with_retry_after() {
    let t = test_app_with(|c| c.request_rate = 3);
    for uri in ["/", "/health", "/api/config"] {
        let (status, _, _) = send_from(&t.app, "192.0.2.1", get_req(uri)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
    }
    for uri in ["/health", "/assets/app-a1b2c3d4.js", "/api/config"] {
        let (status, h, body) = send_from(&t.app, "192.0.2.1", get_req(uri)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{uri}");
        // 3 per minute: one comes back every 20 seconds.
        assert_eq!(h[header::RETRY_AFTER], "20", "{uri}");
        assert_eq!(h[header::REFERRER_POLICY], "no-referrer");
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].is_string());
    }
    // Another address, and another IPv6 /64, have their own budget.
    let (status, _, _) = send_from(&t.app, "192.0.2.2", get_req("/health")).await;
    assert_eq!(status, StatusCode::OK);
    for ip in ["2001:db8:0:1::1", "2001:db8:0:1::2", "2001:db8:0:1::3"] {
        assert_eq!(
            send_from(&t.app, ip, get_req("/health")).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(
        send_from(&t.app, "2001:db8:0:1:abcd::9", get_req("/health"))
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        send_from(&t.app, "2001:db8:0:2::1", get_req("/health"))
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn create_rate_gives_429_with_retry_after() {
    let t = test_app_with(|c| {
        c.create_rate = 2;
        c.create_token = Some("tok".into());
    });
    // Requests refused with 401 do not use the budget.
    for _ in 0..5 {
        let req = create_req("expires=3600", b"x", Some("bad"));
        let (status, _, _) = send_from(&t.app, "192.0.2.1", req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    for _ in 0..2 {
        let req = create_req("expires=3600", b"x", Some("tok"));
        let (status, _, _) = send_from(&t.app, "192.0.2.1", req).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    // 429 comes before a bad query.
    for query in ["expires=3600", "expires=60"] {
        let req = create_req(query, b"x", Some("tok"));
        let (status, h, _) = send_from(&t.app, "192.0.2.1", req).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{query}");
        // 2 per hour: one comes back every 30 minutes.
        assert_eq!(h[header::RETRY_AFTER], "1800");
    }
    // Reads are not creates.
    let (status, _, _) = send_from(&t.app, "192.0.2.1", get_req("/api/config")).await;
    assert_eq!(status, StatusCode::OK);
    let req = create_req("expires=3600", b"x", Some("tok"));
    let (status, _, _) = send_from(&t.app, "192.0.2.9", req).await;
    assert_eq!(status, StatusCode::CREATED);
}

fn forwarded(uri: &str, xff: &str) -> Request<Body> {
    Request::get(uri)
        .header("X-Forwarded-For", xff)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn forwarded_for_is_ignored_without_trusted_proxies() {
    let t = test_app_with(|c| {
        c.request_rate = 1;
        c.trust_proxy = 0;
    });
    let (status, _, _) = send_from(&t.app, "10.0.0.1", forwarded("/health", "203.0.113.1")).await;
    assert_eq!(status, StatusCode::OK);
    // A new address in the header changes nothing: the socket is the client.
    for xff in ["203.0.113.2", "198.51.100.7, 203.0.113.3"] {
        let (status, _, _) = send_from(&t.app, "10.0.0.1", forwarded("/health", xff)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{xff}");
    }
}

#[tokio::test]
async fn forwarded_for_uses_the_last_address_with_one_proxy() {
    let t = test_app_with(|c| {
        c.request_rate = 1;
        c.trust_proxy = 1;
    });
    // All requests come through the same proxy socket.
    let proxy = "10.0.0.1";
    for xff in ["203.0.113.1", "203.0.113.2"] {
        let (status, _, _) = send_from(&t.app, proxy, forwarded("/health", xff)).await;
        assert_eq!(status, StatusCode::OK, "{xff}");
    }
    // A client cannot escape its limit by adding addresses on the left.
    let (status, _, _) = send_from(
        &t.app,
        proxy,
        forwarded("/health", "198.51.100.9, 203.0.113.1"),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    // Without the header, the proxy address itself is the client.
    let req = Request::get("/health").body(Body::empty()).unwrap();
    assert_eq!(send_from(&t.app, proxy, req).await.0, StatusCode::OK);
    let req = Request::get("/health").body(Body::empty()).unwrap();
    assert_eq!(
        send_from(&t.app, proxy, req).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn storage_cap_gives_507_and_tracks_deletes() {
    let t = test_app_with(|c| c.max_storage = 10);
    let (burn_id, _) = create_ok(&t.app, "expires=3600&burn=1", b"123456").await;
    assert_eq!(usage(&t), 6);
    let (status, json) = create(&t.app, "expires=3600", b"12345").await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert!(json["error"].is_string());
    let (del_id, del_token) = create_ok(&t.app, "expires=3600", b"1234").await;
    assert_eq!(usage(&t), 10);
    assert_eq!(
        create(&t.app, "expires=3600", b"1").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    // 413 comes before 507, and 507 before an empty body.
    assert_eq!(
        create(&t.app, "expires=3600", &vec![1u8; MAX_SIZE + 1])
            .await
            .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // A burn read frees its bytes.
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{burn_id}")).await.0,
        StatusCode::OK
    );
    assert_eq!(usage(&t), 4);
    let (exp_id, _) = create_ok(&t.app, "expires=3600", b"abcdef").await;
    assert_eq!(usage(&t), 10);

    // A delete frees its bytes.
    assert_eq!(
        delete(&t.app, &del_id, Some(&del_token)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(usage(&t), 6);

    // Cleanup frees expired pastes.
    t.now.store(START + 3600, Ordering::SeqCst);
    let cleanup = tokio::spawn(bobine::cleanup_loop(t.db.clone(), t.clock.clone()));
    for _ in 0..100 {
        if usage(&t) == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    cleanup.abort();
    assert_eq!(usage(&t), 0);
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{exp_id}/meta")).await.0,
        StatusCode::NOT_FOUND
    );

    // The total survives a restart.
    let (_, _) = create_ok(&t.app, "expires=0", b"1234567").await;
    let config = Config {
        max_storage: 10,
        ..test_config(t.dir.path())
    };
    let db = Db::open(&config.data).unwrap();
    let app = router(AppState::new(db, Arc::new(|| START), &config));
    assert_eq!(usage(&t), 7);
    assert_eq!(
        create(&app, "expires=0", b"1234").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    create_ok(&app, "expires=0", b"123").await;
}

#[tokio::test]
async fn empty_body_is_507_when_already_over_the_cap() {
    let t = test_app(true);
    create_ok(&t.app, "expires=0", b"12345").await;
    // A lower cap after a restart: the store is already over it.
    let config = Config {
        max_storage: 4,
        ..test_config(t.dir.path())
    };
    let app = router(AppState::new(
        Db::open(&config.data).unwrap(),
        Arc::new(|| START),
        &config,
    ));
    assert_eq!(
        create(&app, "expires=0", b"").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    // Under the cap, an empty body is still 400.
    let t = test_app_with(|c| c.max_storage = 4);
    assert_eq!(
        create(&t.app, "expires=0", b"").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn new_security_headers_on_every_response() {
    let t = test_app_with(|c| c.request_rate = 1);
    let csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types bobine dompurify";
    let mut responses = Vec::new();
    for uri in [
        "/",
        "/abc123XYZ0",
        "/health",
        "/robots.txt",
        "/assets/app-a1b2c3d4.js",
        "/api/config",
        "/no/such/route",
    ] {
        responses.push((uri, send(&t.app, get_req(uri)).await.1));
    }
    // A 429 from the limiter.
    send_from(&t.app, "192.0.2.1", get_req("/health")).await;
    let (status, h, _) = send_from(&t.app, "192.0.2.1", get_req("/health")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    responses.push(("429", h));
    for (uri, h) in responses {
        assert_eq!(h[header::CONTENT_SECURITY_POLICY], csp, "{uri}");
        assert_eq!(
            h[header::STRICT_TRANSPORT_SECURITY],
            "max-age=63072000; includeSubDomains",
            "{uri}"
        );
        assert_eq!(h["cross-origin-opener-policy"], "same-origin", "{uri}");
        assert_eq!(h["cross-origin-resource-policy"], "same-origin", "{uri}");
        assert_eq!(
            h["permissions-policy"],
            "camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=()",
            "{uri}"
        );
    }
}

#[tokio::test]
async fn robots_tag_only_on_paste_and_api_routes() {
    let t = test_app(true);
    let (id, token) = create_ok(&t.app, "expires=3600", b"x").await;
    for uri in [
        format!("/{id}"),
        "/AAAAAAAAAA".to_owned(),
        "/api/config".to_owned(),
        format!("/api/pastes/{id}"),
        format!("/api/pastes/{id}/meta"),
        "/api/pastes/AAAAAAAAAA".to_owned(),
        "/api/nothing".to_owned(),
    ] {
        let (_, h, _) = get(&t.app, &uri).await;
        assert_eq!(h["x-robots-tag"], "noindex, nofollow", "{uri}");
    }
    let (status, h, _) = send(&t.app, create_req("expires=3600", b"y", None)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(h["x-robots-tag"], "noindex, nofollow");
    let req = Request::delete(format!("/api/pastes/{id}"))
        .header("X-Delete-Token", token)
        .body(Body::empty())
        .unwrap();
    let (status, h, _) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(h["x-robots-tag"], "noindex, nofollow");
    for uri in [
        "/",
        "/assets/app-a1b2c3d4.js",
        "/assets/logo.svg",
        "/favicon.ico",
        "/robots.txt",
        "/llms.txt",
        "/manifest.webmanifest",
    ] {
        let (status, h, _) = get(&t.app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(!h.contains_key("x-robots-tag"), "{uri}");
    }
}

fn wal_len(t: &TestApp) -> u64 {
    std::fs::metadata(t.dir.path().join("bobine.db-wal")).map_or(0, |m| m.len())
}

async fn wait_for_empty_wal(t: &TestApp) {
    for _ in 0..150 {
        if wal_len(t) == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the WAL still holds {} bytes", wal_len(t));
}

fn file_contains(file: &std::path::Path, needle: &[u8]) -> bool {
    let data = std::fs::read(file).unwrap_or_default();
    data.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn burn_read_and_delete_empty_the_wal() {
    let t = test_app(true);
    let secret = b"burn-secret-7f3a9c-burn-secret-7f3a9c";
    let (id, _) = create_ok(&t.app, "expires=3600&burn=1", secret).await;
    assert!(wal_len(&t) > 0, "the insert should be in the WAL");
    let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], secret);
    wait_for_empty_wal(&t).await;
    // secure_delete and the checkpoint leave no copy on disk.
    assert!(!file_contains(&t.dir.path().join("bobine.db"), secret));

    let secret = b"delete-secret-1b2c3d-delete-secret";
    let (id, token) = create_ok(&t.app, "expires=3600", secret).await;
    assert!(wal_len(&t) > 0);
    assert_eq!(
        delete(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    wait_for_empty_wal(&t).await;
    assert!(!file_contains(&t.dir.path().join("bobine.db"), secret));
}

#[tokio::test]
async fn cleanup_empties_the_wal() {
    let t = test_app(true);
    let secret = b"expired-secret-5e6f7a-expired";
    create_ok(&t.app, "expires=3600", secret).await;
    assert!(wal_len(&t) > 0);
    t.now.store(START + 3600, Ordering::SeqCst);
    let cleanup = tokio::spawn(bobine::cleanup_loop(t.db.clone(), t.clock.clone()));
    wait_for_empty_wal(&t).await;
    cleanup.abort();
    assert!(!file_contains(&t.dir.path().join("bobine.db"), secret));
}

#[tokio::test]
async fn public_url_adds_tags_to_the_page() {
    let t = test_app_with(|c| c.public_url = Some("https://bin.example.com".into()));
    for uri in ["/", "/abc123XYZ0"] {
        let req = Request::get(uri)
            .header(header::ACCEPT_ENCODING, "br, gzip")
            .body(Body::empty())
            .unwrap();
        let (status, h, body) = send(&t.app, req).await;
        assert_eq!(status, StatusCode::OK);
        // The precompressed copies hold the old page, so this one is sent as is.
        assert!(!h.contains_key(header::CONTENT_ENCODING), "{uri}");
        assert_eq!(h[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(h[header::CACHE_CONTROL], "no-cache");
        let html = String::from_utf8(body.to_vec()).unwrap();
        for tag in [
            r#"<link rel="canonical" href="https://bin.example.com/">"#,
            r#"<meta property="og:url" content="https://bin.example.com/">"#,
            r#"<meta property="og:image" content="https://bin.example.com/assets/og.png">"#,
            r#"<meta name="twitter:image" content="https://bin.example.com/assets/og.png">"#,
        ] {
            assert!(html.contains(tag), "{uri}: {tag}");
        }
        assert!(!html.contains("<!--bobine:public-->"));
    }
    // Without a public URL, the marker stays and compression works.
    let t = test_app(true);
    let req = Request::get("/")
        .header(header::ACCEPT_ENCODING, "br")
        .body(Body::empty())
        .unwrap();
    let (_, h, body) = send(&t.app, req).await;
    assert_eq!(h[header::CONTENT_ENCODING], "br");
    assert_eq!(&body[..], &fixture("index.html.br")[..]);
    let (_, _, body) = get(&t.app, "/").await;
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("<!--bobine:public-->"));
    assert!(!html.contains("canonical"));
}

#[tokio::test]
async fn public_url_is_escaped_in_the_page() {
    // Config::from_env refuses such a URL; the escaping is a second guard.
    let t = test_app_with(|c| c.public_url = Some(r#"https://x.test/"><script>a&b'"#.into()));
    let (_, _, body) = get(&t.app, "/").await;
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(!html.contains("<script>a"));
    assert!(html.contains(
        r#"<link rel="canonical" href="https://x.test/&quot;&gt;&lt;script&gt;a&amp;b&#39;/">"#
    ));
}

#[tokio::test]
async fn previous_schema_is_migrated() {
    use sha2::{Digest, Sha256};
    let dir = TempDir::new_in(scratch()).unwrap();
    let read_hash = Sha256::digest(TOKEN.as_bytes()).to_vec();
    {
        // The schema with read tokens, before `protected` and the usage table.
        let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE pastes (
                 id TEXT PRIMARY KEY NOT NULL,
                 data BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 burn INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 expires_at INTEGER,
                 token_hash BLOB NOT NULL,
                 read_hash BLOB
             );
             CREATE INDEX pastes_expires_at ON pastes (expires_at)
                 WHERE expires_at IS NOT NULL;
             PRAGMA user_version = 1;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pastes VALUES ('OldPaste01', x'010203', 3, 1, 1800000000, NULL, x'00', ?1)",
            [&read_hash],
        )
        .unwrap();
    }
    let config = Config {
        max_storage: 5,
        ..test_config(dir.path())
    };
    let app = router(AppState::new(
        Db::open(&config.data).unwrap(),
        Arc::new(|| START),
        &config,
    ));
    let (status, _, body) = get(&app, "/api/pastes/OldPaste01/meta").await;
    assert_eq!(status, StatusCode::OK);
    let m: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(m["protected"], false);
    assert_eq!(m["burn"], true);
    // The old paste counts towards the cap.
    assert_eq!(
        create(&app, "expires=0", b"123").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    let (status, _, body) = get(&app, "/api/pastes/OldPaste01").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], [1, 2, 3]);
    create_ok(&app, "expires=0&protected=1", b"12345").await;

    let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
    let (version, bytes): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), (SELECT bytes FROM usage)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((version, bytes), (3, 5));
    drop(conn);
    // Opening again keeps the total.
    Db::open(&config.data).unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
    let bytes: i64 = conn
        .query_row("SELECT bytes FROM usage", [], |r| r.get(0))
        .unwrap();
    assert_eq!(bytes, 5);
}

fn page_req(
    uri: &str,
    cookie: Option<&str>,
    lang: Option<&str>,
    enc: Option<&str>,
) -> Request<Body> {
    let mut req = Request::get(uri);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    if let Some(l) = lang {
        req = req.header(header::ACCEPT_LANGUAGE, l);
    }
    if let Some(e) = enc {
        req = req.header(header::ACCEPT_ENCODING, e);
    }
    req.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn page_language_follows_cookie_then_header() {
    let t = test_app(true);
    let cases = [
        (None, None, "en", "index.html"),
        (Some("bobine_lang=es"), Some("fr"), "es", "index.es.html"),
        (
            Some("theme=dark; bobine_lang=fr"),
            None,
            "fr",
            "index.fr.html",
        ),
        (Some("bobine_lang=xx"), Some("es"), "es", "index.es.html"),
        (None, Some("es;q=0.5, fr;q=0.9"), "fr", "index.fr.html"),
        (None, Some("fr-CA"), "fr", "index.fr.html"),
        (None, Some("de-DE, ja;q=0.8"), "en", "index.html"),
        (None, Some("*"), "en", "index.html"),
    ];
    for uri in ["/", "/abc123XYZ0"] {
        for (cookie, lang, want, file) in cases {
            let (status, h, body) = send(&t.app, page_req(uri, cookie, lang, None)).await;
            assert_eq!(status, StatusCode::OK, "{uri} {cookie:?} {lang:?}");
            assert_eq!(
                h[header::CONTENT_LANGUAGE],
                want,
                "{uri} {cookie:?} {lang:?}"
            );
            assert_eq!(h[header::VARY], "accept-encoding, accept-language, cookie");
            assert_eq!(h.get_all(header::VARY).iter().count(), 1);
            assert_eq!(&body[..], &fixture(file)[..], "{uri} {cookie:?} {lang:?}");
        }
    }
    // Assets keep their own Vary and get no Content-Language.
    let (_, h, _) = send(
        &t.app,
        page_req(
            "/assets/app-a1b2c3d4.js",
            Some("bobine_lang=fr"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(h[header::VARY], "accept-encoding");
    assert!(!h.contains_key(header::CONTENT_LANGUAGE));
}

#[tokio::test]
async fn each_language_page_negotiates_compression() {
    let t = test_app(true);
    let cases = [
        ("bobine_lang=fr", "br, gzip", Some("br"), "index.fr.html.br"),
        ("bobine_lang=fr", "gzip", Some("gzip"), "index.fr.html.gz"),
        // The Spanish fixture has only a gzip copy.
        (
            "bobine_lang=es",
            "br, gzip",
            Some("gzip"),
            "index.es.html.gz",
        ),
        ("bobine_lang=es", "br", None, "index.es.html"),
        ("bobine_lang=en", "br", Some("br"), "index.html.br"),
    ];
    for (cookie, accept, want, file) in cases {
        let (status, h, body) = send(&t.app, page_req("/", Some(cookie), None, Some(accept))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            h.get(header::CONTENT_ENCODING).map(|v| v.to_str().unwrap()),
            want,
            "{cookie} {accept}"
        );
        assert_eq!(&body[..], &fixture(file)[..], "{cookie} {accept}");
    }
}

#[tokio::test]
async fn public_url_is_injected_in_every_language() {
    let t = test_app_with(|c| c.public_url = Some("https://bin.example.com".into()));
    for (cookie, lang, html_lang) in [
        ("bobine_lang=en", "en", r#"<html lang="en">"#),
        ("bobine_lang=fr", "fr", r#"<html lang="fr">"#),
        ("bobine_lang=es", "es", r#"<html lang="es">"#),
    ] {
        let (status, h, body) =
            send(&t.app, page_req("/", Some(cookie), None, Some("br, gzip"))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(h[header::CONTENT_LANGUAGE], lang);
        assert_eq!(h[header::VARY], "accept-encoding, accept-language, cookie");
        assert!(!h.contains_key(header::CONTENT_ENCODING));
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains(html_lang), "{lang}");
        assert!(
            html.contains(r#"<link rel="canonical" href="https://bin.example.com/">"#),
            "{lang}"
        );
        assert!(!html.contains("<!--bobine:public-->"), "{lang}");
    }
}

#[tokio::test]
async fn pending_paste_is_hidden_until_confirmed() {
    let t = test_app(true);
    let (_, _, missing) = get(&t.app, "/api/pastes/AAAAAAAAAA").await;
    let (id, token) = create_pending(&t.app, "expires=3600", b"wait").await;
    for uri in [
        format!("/api/pastes/{id}"),
        format!("/api/pastes/{id}/meta"),
    ] {
        let (status, _, body) = get(&t.app, &uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(body, missing, "{uri}");
    }
    // A wrong or missing token does not confirm.
    for bad in [None, Some("wrong"), Some(OTHER_TOKEN)] {
        assert_eq!(confirm(&t.app, &id, bad).await, StatusCode::NOT_FOUND);
    }
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}/meta")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        confirm(&t.app, "AAAAAAAAAA", Some(&token)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"wait");
}

#[tokio::test]
async fn confirm_sets_the_expiry_once() {
    let t = test_app(true);
    let (id, token) = create_pending(&t.app, "expires=3600", b"x").await;
    t.now.store(START + 100, Ordering::SeqCst);
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    let expiry =
        |body: Bytes| serde_json::from_slice::<Value>(&body).unwrap()["expires_at"].clone();
    let (_, _, body) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
    // Counted from the confirmation.
    assert_eq!(expiry(body), START + 100 + 3600);
    t.now.store(START + 200, Ordering::SeqCst);
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    let (_, _, body) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
    assert_eq!(expiry(body), START + 100 + 3600);
    // Never stays never.
    let (id, token) = create_pending(&t.app, "expires=0", b"x").await;
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    let (_, _, body) = get(&t.app, &format!("/api/pastes/{id}/meta")).await;
    assert!(expiry(body).is_null());
    t.now.store(START + 10 * 86400, Ordering::SeqCst);
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn confirm_has_api_headers() {
    let t = test_app(true);
    let (id, token) = create_pending(&t.app, "expires=3600", b"x").await;
    let req = Request::post(format!("/api/pastes/{id}/confirm"))
        .header("X-Delete-Token", &token)
        .body(Body::empty())
        .unwrap();
    let (status, h, _) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    assert_eq!(h["x-robots-tag"], "noindex, nofollow");
    // Confirm counts towards the request rate like any route.
    let t = test_app_with(|c| c.request_rate = 1);
    let (id, token) = create_pending(&t.app, "expires=3600", b"x").await;
    let req = || {
        Request::post(format!("/api/pastes/{id}/confirm"))
            .header("X-Delete-Token", &token)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send_from(&t.app, "192.0.2.1", req()).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, h, _) = send_from(&t.app, "192.0.2.1", req()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(h.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn unconfirmed_paste_expires_after_five_minutes() {
    let t = test_app_with(|c| c.max_storage = 10);
    let (id, token) = create_pending(&t.app, "expires=0", b"123456").await;
    // Pending pastes count towards the cap.
    assert_eq!(usage(&t), 6);
    assert_eq!(
        create(&t.app, "expires=0", b"12345").await.0,
        StatusCode::INSUFFICIENT_STORAGE
    );
    t.now.store(START + 299, Ordering::SeqCst);
    assert_eq!(rows(&t), 1);
    t.now.store(START + 300, Ordering::SeqCst);
    // Too late to confirm, even with the right token.
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NOT_FOUND
    );
    let cleanup = tokio::spawn(bobine::cleanup_loop(t.db.clone(), t.clock.clone()));
    for _ in 0..100 {
        if rows(&t) == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    cleanup.abort();
    assert_eq!(rows(&t), 0);
    assert_eq!(usage(&t), 0);
    create_ok(&t.app, "expires=0", b"1234567890").await;
}

fn rows(t: &TestApp) -> i64 {
    let conn = rusqlite::Connection::open(t.dir.path().join("bobine.db")).unwrap();
    conn.query_row("SELECT count(*) FROM pastes", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn burn_paste_cannot_be_read_before_confirm() {
    let t = test_app(true);
    let (id, token) = create_pending(&t.app, "expires=3600&burn=1", b"once").await;
    for _ in 0..3 {
        assert_eq!(
            get(&t.app, &format!("/api/pastes/{id}")).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        rows(&t),
        1,
        "a read of a pending burn paste must not delete it"
    );
    assert_eq!(
        confirm(&t.app, &id, Some(&token)).await,
        StatusCode::NO_CONTENT
    );
    let (status, _, body) = get(&t.app, &format!("/api/pastes/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"once");
    assert_eq!(rows(&t), 0);
}

#[tokio::test]
async fn burn_statement_refuses_pending_rows() {
    // The DELETE itself checks pending, so a row made pending after the
    // first SELECT still survives. Mark a confirmed row pending by hand.
    let t = test_app(true);
    let (id, _) = create_ok(&t.app, "expires=3600&burn=1", b"once").await;
    let conn = rusqlite::Connection::open(t.dir.path().join("bobine.db")).unwrap();
    conn.execute("UPDATE pastes SET pending = 1 WHERE id = ?1", [&id])
        .unwrap();
    assert_eq!(
        get(&t.app, &format!("/api/pastes/{id}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(rows(&t), 1);
}

#[tokio::test]
async fn rows_from_before_confirm_count_as_confirmed() {
    use sha2::{Digest, Sha256};
    let dir = TempDir::new_in(scratch()).unwrap();
    let read_hash = Sha256::digest(TOKEN.as_bytes()).to_vec();
    {
        // Schema version 2: protected and usage, no pending.
        let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE pastes (
                 id TEXT PRIMARY KEY NOT NULL,
                 data BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 burn INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 expires_at INTEGER,
                 token_hash BLOB NOT NULL,
                 read_hash BLOB,
                 protected INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE usage (id INTEGER PRIMARY KEY CHECK (id = 1), bytes INTEGER NOT NULL);
             INSERT INTO usage VALUES (1, 2);
             PRAGMA user_version = 2;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pastes VALUES ('OldPaste02', x'0909', 2, 0, 1800000000, NULL, x'00', ?1, 0)",
            [&read_hash],
        )
        .unwrap();
    }
    let config = test_config(dir.path());
    let app = router(AppState::new(
        Db::open(&config.data).unwrap(),
        Arc::new(|| START),
        &config,
    ));
    let (status, _, body) = get(&app, "/api/pastes/OldPaste02").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], [9, 9]);
    let conn = rusqlite::Connection::open(dir.path().join("bobine.db")).unwrap();
    let (version, bytes): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), (SELECT bytes FROM usage)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((version, bytes), (3, 2));
}

#[tokio::test]
async fn origin_trial_header_is_only_on_pages() {
    let with = test_app_with(|c| c.origin_trial_token = Some("test-token".into()));
    let without = test_app(true);
    let (id, _) = create_ok(&with.app, "expires=3600", b"123").await;
    for uri in ["/", "/abc123XYZ0"] {
        let (status, h, _) = get(&with.app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(h["origin-trial"], "test-token", "{uri}");
        let (_, h, _) = get(&without.app, uri).await;
        assert!(h.get("origin-trial").is_none(), "{uri}");
    }
    for uri in [
        "/api/config".to_string(),
        format!("/api/pastes/{id}/meta"),
        "/health".into(),
        "/favicon.ico".into(),
        "/robots.txt".into(),
        "/assets/app-a1b2c3d4.js".into(),
        "/not-an-id".into(),
    ] {
        let (_, h, _) = get(&with.app, &uri).await;
        assert!(h.get("origin-trial").is_none(), "{uri}");
    }
}
