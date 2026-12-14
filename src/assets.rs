//! The web page and its files, built into the binary, with precompressed copies.

use std::borrow::Cow;

use axum::body::Body;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

// build.rs makes sure dist/ holds a build. Tests use a small fixture instead.
#[cfg(not(feature = "test-ui"))]
#[derive(RustEmbed)]
#[folder = "dist/"]
struct Ui;

#[cfg(feature = "test-ui")]
#[derive(RustEmbed)]
#[folder = "tests/fixtures/dist/"]
struct Ui;

pub const CACHE_PAGE: &str = "no-cache";
const CACHE_SHORT: &str = "public, max-age=300";
const CACHE_IMMUTABLE: &str = "public, max-age=31536000, immutable";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Br,
    Gzip,
    Identity,
}

/// Picks the best encoding the client accepts among the copies that exist.
#[must_use]
pub fn choose_encoding(accept: Option<&str>, has_br: bool, has_gz: bool) -> Encoding {
    let accept = accept.unwrap_or("");
    if has_br && accepts(accept, "br") {
        Encoding::Br
    } else if has_gz && accepts(accept, "gzip") {
        Encoding::Gzip
    } else {
        Encoding::Identity
    }
}

/// True when `coding` has a q above 0, by name or through `*`.
fn accepts(accept: &str, coding: &str) -> bool {
    let mut star = None;
    for item in accept.split(',') {
        let mut parts = item.split(';');
        let name = parts.next().unwrap_or("").trim();
        let mut q = 1.0f32;
        for param in parts {
            if let Some((k, v)) = param.split_once('=')
                && k.trim().eq_ignore_ascii_case("q")
            {
                q = v.trim().parse().unwrap_or(0.0);
            }
        }
        if name.eq_ignore_ascii_case(coding) {
            return q > 0.0;
        }
        if name == "*" {
            star = Some(q > 0.0);
        }
    }
    star.unwrap_or(false)
}

/// Built files carry a content hash (`app-a1b2c3d4.js`), so they never change.
/// Vendor files keep their plain names and may change between releases.
#[must_use]
pub fn cache_policy(name: &str) -> &'static str {
    if has_ext(name, "html") {
        return CACHE_PAGE;
    }
    if name.starts_with("vendor/") {
        return CACHE_SHORT;
    }
    let file = name.rsplit('/').next().unwrap_or(name);
    let stem = file.split('.').next().unwrap_or(file);
    let hashed = stem.rsplit_once('-').is_some_and(|(_, h)| {
        h.len() == 8
            && h.bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    });
    if hashed { CACHE_IMMUTABLE } else { CACHE_SHORT }
}

/// True when `name` ends with `.ext`, in any case.
fn has_ext(name: &str, ext: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn content_type(name: &str) -> String {
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let mime = mime.essence_str();
    if has_ext(name, "webmanifest") {
        return "application/manifest+json".to_owned();
    }
    if mime.starts_with("text/") || mime.ends_with("javascript") || mime.ends_with("json") {
        format!("{mime}; charset=utf-8")
    } else {
        mime.to_owned()
    }
}

/// Builds the response for `name`, or `None` if it does not exist.
/// `lookup` returns a file's bytes; tests pass their own files.
pub fn serve<F>(name: &str, accept: Option<&str>, lookup: F) -> Option<Response>
where
    F: Fn(&str) -> Option<Cow<'static, [u8]>>,
{
    // Compressed copies are only reachable through negotiation.
    if has_ext(name, "br") || has_ext(name, "gz") {
        return None;
    }
    let br = format!("{name}.br");
    let gz = format!("{name}.gz");
    let has_br = lookup(&br).is_some();
    let has_gz = lookup(&gz).is_some();
    let (data, encoding) = match choose_encoding(accept, has_br, has_gz) {
        Encoding::Br => (lookup(&br)?, Some("br")),
        Encoding::Gzip => (lookup(&gz)?, Some("gzip")),
        Encoding::Identity => (lookup(name)?, None),
    };
    let mut res = (
        [
            (header::CONTENT_TYPE, content_type(name)),
            (header::CACHE_CONTROL, cache_policy(name).to_owned()),
        ],
        Body::from(data),
    )
        .into_response();
    let h = res.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    if let Some(enc) = encoding {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static(enc));
    }
    Some(res)
}

pub fn serve_embedded(name: &str, accept: Option<&str>) -> Option<Response> {
    serve(name, accept, embedded)
}

/// Returns the raw bytes of an embedded file.
#[must_use]
pub fn embedded(name: &str) -> Option<Cow<'static, [u8]>> {
    Ui::get(name).map(|f| f.data)
}
