// Tests may panic: a failed unwrap is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::borrow::Cow;
use std::collections::HashMap;

use axum::http::{StatusCode, header};
use axum::response::Response;
use bobine::assets::{Encoding, cache_policy, choose_encoding, serve};
use http_body_util::BodyExt;

/// A tiny dist/ with a hashed script, its two compressed copies,
/// and a vendor file that only has a gzip copy.
fn fixture() -> HashMap<&'static str, &'static [u8]> {
    HashMap::from([
        ("app-a1b2c3d4.js", &b"raw js"[..]),
        ("app-a1b2c3d4.js.br", &b"brotli js"[..]),
        ("app-a1b2c3d4.js.gz", &b"gzip js"[..]),
        ("vendor/lib.min.js", &b"raw lib"[..]),
        ("vendor/lib.min.js.gz", &b"gzip lib"[..]),
        ("index.html", &b"<html>"[..]),
        ("index.html.br", &b"brotli html"[..]),
    ])
}

async fn fetch(name: &str, accept: Option<&str>) -> Option<(Response, Vec<u8>)> {
    let files = fixture();
    let res = serve(name, accept, |n| files.get(n).map(|b| Cow::Borrowed(*b)))?;
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes().to_vec();
    Some((
        Response::from_parts(parts, axum::body::Body::empty()),
        bytes,
    ))
}

fn encoding(res: &Response) -> Option<&str> {
    res.headers()
        .get(header::CONTENT_ENCODING)
        .map(|v| v.to_str().unwrap())
}

#[tokio::test]
async fn negotiates_br_then_gzip_then_raw() {
    let cases = [
        (
            Some("gzip, deflate, br, zstd"),
            Some("br"),
            &b"brotli js"[..],
        ),
        (Some("br"), Some("br"), b"brotli js"),
        (Some("gzip"), Some("gzip"), b"gzip js"),
        (Some("GZIP"), Some("gzip"), b"gzip js"),
        (Some("identity"), None, b"raw js"),
        (Some(""), None, b"raw js"),
        (None, None, b"raw js"),
        (Some("br;q=0, gzip;q=0.5"), Some("gzip"), b"gzip js"),
        (Some("br;q=0, gzip; q=0"), None, b"raw js"),
        (Some("br; q=0.0, *"), Some("gzip"), b"gzip js"),
        (Some("*"), Some("br"), b"brotli js"),
        (Some("*;q=0"), None, b"raw js"),
    ];
    for (accept, want_enc, want_body) in cases {
        let (res, body) = fetch("app-a1b2c3d4.js", accept).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{accept:?}");
        assert_eq!(encoding(&res), want_enc, "{accept:?}");
        assert_eq!(body, want_body, "{accept:?}");
        // The type comes from the original name, whatever the encoding.
        assert_eq!(
            res.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert_eq!(res.headers()[header::VARY], "accept-encoding");
    }
}

#[tokio::test]
async fn falls_back_when_a_copy_is_missing() {
    let (res, body) = fetch("vendor/lib.min.js", Some("br, gzip")).await.unwrap();
    assert_eq!(encoding(&res), Some("gzip"));
    assert_eq!(body, b"gzip lib");

    let (res, body) = fetch("index.html", Some("gzip")).await.unwrap();
    assert_eq!(encoding(&res), None);
    assert_eq!(body, b"<html>");
    assert_eq!(res.headers()[header::VARY], "accept-encoding");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(
        res.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
}

#[tokio::test]
async fn compressed_copies_are_not_files() {
    for name in ["app-a1b2c3d4.js.br", "app-a1b2c3d4.js.gz", "index.html.br"] {
        assert!(fetch(name, Some("br, gzip")).await.is_none(), "{name}");
        assert!(fetch(name, None).await.is_none(), "{name}");
    }
    assert!(fetch("missing.js", Some("br")).await.is_none());
}

#[tokio::test]
async fn caching_depends_on_the_name() {
    let (res, _) = fetch("app-a1b2c3d4.js", None).await.unwrap();
    assert_eq!(
        res.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    let (res, _) = fetch("vendor/lib.min.js", None).await.unwrap();
    assert_eq!(res.headers()[header::CACHE_CONTROL], "public, max-age=300");

    let immutable = "public, max-age=31536000, immutable";
    assert_eq!(cache_policy("app-a1b2c3d4.js"), immutable);
    assert_eq!(cache_policy("chunk-0k9x2m7q.css"), immutable);
    assert_eq!(cache_policy("theme-xnmnhkmq.js"), immutable);
    assert_eq!(cache_policy("sub/app-a1b2c3d4.min.js"), immutable);
    for short in [
        "logo.svg",
        "theme.js",
        "vendor/purify-12345678.min.js",
        "vendor/marked.min.js",
        "highlight-default.css",
        "my-app.js",
    ] {
        assert_eq!(cache_policy(short), "public, max-age=300", "{short}");
    }
    assert_eq!(cache_policy("index.html"), "no-cache");
}

#[test]
fn choose_encoding_needs_the_copy() {
    assert_eq!(choose_encoding(Some("br"), false, true), Encoding::Identity);
    assert_eq!(
        choose_encoding(Some("br, gzip"), false, true),
        Encoding::Gzip
    );
    assert_eq!(choose_encoding(Some("br, gzip"), true, true), Encoding::Br);
    assert_eq!(
        choose_encoding(Some("gzip;q=bad"), false, true),
        Encoding::Identity
    );
}
