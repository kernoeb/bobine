pub mod assets;
mod db;
pub mod limit;
mod net;

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

pub use db::Db;
use limit::Limiter;

const EXPIRY_CHOICES: [i64; 4] = [3600, 86_400, 604_800, 0];
const ID_LEN: usize = 10;
const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types bobine dompurify";
const HSTS: &str = "max-age=63072000; includeSubDomains";
const PERMISSIONS_POLICY: &str =
    "camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=()";
const NO_INDEX: &str = "noindex, nofollow";
const PUBLIC_MARKER: &str = "<!--bobine:public-->";
/// Files that browsers and crawlers ask for at the site root.
const ROOT_FILES: [&str; 5] = [
    "favicon.ico",
    "apple-touch-icon.png",
    "manifest.webmanifest",
    "robots.txt",
    "llms.txt",
];

/// Returns the current Unix time in seconds. Tests pass their own clock.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    })
}

#[derive(Clone, Debug)]
pub struct Config {
    pub addr: String,
    pub data: PathBuf,
    pub max_size: usize,
    pub allow_never: bool,
    /// Total bytes of all pastes; 0 means no cap.
    pub max_storage: u64,
    pub create_token: Option<String>,
    /// Pastes per address per hour; 0 means no limit.
    pub create_rate: u32,
    /// Requests per address per minute; 0 means no limit.
    pub request_rate: u32,
    /// How many reverse proxies add an address to `X-Forwarded-For`.
    pub trust_proxy: usize,
    /// Normalised, without a trailing slash.
    pub public_url: Option<String>,
    /// Sent as `Origin-Trial` on the HTML pages, so Chrome turns on its tools API for agents.
    pub origin_trial_token: Option<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            addr: "0.0.0.0:8080".into(),
            data: "./data".into(),
            max_size: 10 * 1024 * 1024,
            allow_never: true,
            max_storage: 1024 * 1024 * 1024,
            create_token: None,
            create_rate: 60,
            request_rate: 600,
            trust_proxy: 0,
            public_url: None,
            origin_trial_token: None,
        }
    }
}

impl Config {
    /// Reads the settings from `BOBINE_*` environment variables.
    ///
    /// # Errors
    ///
    /// Returns a message naming the variable when a value is not valid.
    pub fn from_env() -> Result<Config, String> {
        fn number<T: std::str::FromStr>(
            name: &str,
            v: Option<String>,
            default: T,
        ) -> Result<T, String> {
            match v {
                Some(v) => v
                    .trim()
                    .parse()
                    .map_err(|_| format!("{name} is not a valid number: {v}")),
                None => Ok(default),
            }
        }
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let d = Config::default();
        let allow_never = match var("BOBINE_ALLOW_NEVER").map(|v| v.trim().to_ascii_lowercase()) {
            None => true,
            Some(v) if matches!(v.as_str(), "1" | "true" | "yes" | "on") => true,
            Some(v) if matches!(v.as_str(), "0" | "false" | "no" | "off") => false,
            Some(v) => return Err(format!("BOBINE_ALLOW_NEVER must be true or false: {v}")),
        };
        let public_url = match var("BOBINE_PUBLIC_URL") {
            Some(v) => Some(normalise_public_url(&v)?),
            None => None,
        };
        // The token is used as given: spaces inside it count.
        let create_token = std::env::var("BOBINE_CREATE_TOKEN")
            .ok()
            .filter(|v| !v.is_empty());
        if let Some(t) = &create_token {
            check_create_token(t)?;
        }
        let origin_trial_token = var("BOBINE_ORIGIN_TRIAL_TOKEN");
        if let Some(t) = &origin_trial_token {
            check_origin_trial_token(t)?;
        }
        Ok(Config {
            addr: var("BOBINE_ADDR").unwrap_or(d.addr),
            data: var("BOBINE_DATA").map(Into::into).unwrap_or(d.data),
            max_size: number("BOBINE_MAX_SIZE", var("BOBINE_MAX_SIZE"), d.max_size)?,
            allow_never,
            max_storage: number(
                "BOBINE_MAX_STORAGE",
                var("BOBINE_MAX_STORAGE"),
                d.max_storage,
            )?,
            create_token,
            create_rate: number(
                "BOBINE_CREATE_RATE",
                var("BOBINE_CREATE_RATE"),
                d.create_rate,
            )?,
            request_rate: number(
                "BOBINE_REQUEST_RATE",
                var("BOBINE_REQUEST_RATE"),
                d.request_rate,
            )?,
            trust_proxy: number(
                "BOBINE_TRUST_PROXY",
                var("BOBINE_TRUST_PROXY"),
                d.trust_proxy,
            )?,
            public_url,
            origin_trial_token,
        })
    }
}

/// Browsers send only printable ASCII in a header, and they drop spaces at
/// either end. Any other token could never match, so refuse it at start-up.
///
/// # Errors
///
/// Returns a message when the token has other characters or edge spaces.
pub fn check_create_token(t: &str) -> Result<(), String> {
    let printable = t.bytes().all(|b| (0x20..=0x7e).contains(&b));
    if !printable || t.starts_with(' ') || t.ends_with(' ') {
        return Err(
            "BOBINE_CREATE_TOKEN must use printable ASCII characters only, with no space at the start or end"
                .into(),
        );
    }
    Ok(())
}

/// The token goes into a header as is, so it must be visible ASCII.
///
/// # Errors
///
/// Returns a message when the token has a space or any other character.
pub fn check_origin_trial_token(t: &str) -> Result<(), String> {
    if !t.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(
            "BOBINE_ORIGIN_TRIAL_TOKEN must use printable ASCII characters only, with no spaces"
                .into(),
        );
    }
    Ok(())
}

/// Checks that `raw` is an http or https URL and drops trailing slashes.
///
/// # Errors
///
/// Returns a message when `raw` is not such a URL.
pub fn normalise_public_url(raw: &str) -> Result<String, String> {
    let err = || {
        format!(
            "BOBINE_PUBLIC_URL must be an http or https URL such as https://bin.example.com: {raw}"
        )
    };
    let url = raw.trim().trim_end_matches('/');
    let lower = url.to_ascii_lowercase();
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|s| lower.starts_with(s))
        .ok_or_else(err)?;
    let rest = url.get(scheme.len()..).ok_or_else(err)?;
    let host = rest.split('/').next().unwrap_or("");
    let bad = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '?' | '#' | '"' | '\'' | '<' | '>' | '\\' | '`')
    };
    if host.is_empty() || rest.chars().any(bad) {
        return Err(err());
    }
    Ok(format!("{scheme}{rest}"))
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// Replaces the public marker in `html` with absolute URL tags.
fn public_page(html: &str, url: &str) -> Option<String> {
    if !html.contains(PUBLIC_MARKER) {
        return None;
    }
    let u = escape_attr(url);
    let tags = format!(
        "<link rel=\"canonical\" href=\"{u}/\">\
         <meta property=\"og:url\" content=\"{u}/\">\
         <meta property=\"og:image\" content=\"{u}/assets/og.png\">\
         <meta name=\"twitter:image\" content=\"{u}/assets/og.png\">"
    );
    Some(html.replacen(PUBLIC_MARKER, &tags, 1))
}

#[derive(Clone)]
pub struct AppState {
    db: Db,
    clock: Clock,
    allow_never: bool,
    max_size: usize,
    max_storage: u64,
    create_token_hash: Option<Vec<u8>>,
    create_limit: Arc<Limiter>,
    request_limit: Arc<Limiter>,
    trust_proxy: usize,
    /// Which language pages the build holds, in `LANGS` order.
    has_page: [bool; 3],
    /// Each page with public URL tags, when `BOBINE_PUBLIC_URL` is set.
    public_pages: [Option<Bytes>; 3],
    /// The `Origin-Trial` header for the HTML pages, when a token is set.
    origin_trial: Option<HeaderValue>,
    /// Zero except in tests, which slow the insert down on purpose.
    insert_delay: Duration,
}

impl AppState {
    pub fn new(db: Db, clock: Clock, config: &Config) -> AppState {
        // The precompressed copies no longer match this page, so it is served
        // as is. It is a few KiB, so it still fits in the first round trip.
        let has_page = LANGS.map(|(_, file)| assets::embedded(file).is_some());
        let public_pages = LANGS.map(|(_, file)| {
            let url = config.public_url.as_deref()?;
            let html = assets::embedded(file)?;
            let page = public_page(&String::from_utf8_lossy(&html), url);
            if page.is_none() {
                eprintln!("bobine: {file} has no {PUBLIC_MARKER} marker, so BOBINE_PUBLIC_URL is not used in it");
            }
            page.map(Bytes::from)
        });
        AppState {
            db,
            clock,
            allow_never: config.allow_never,
            max_size: config.max_size,
            max_storage: config.max_storage,
            create_token_hash: config.create_token.as_deref().map(|t| sha256(t.as_bytes())),
            create_limit: Arc::new(Limiter::new(config.create_rate, Duration::from_secs(3600))),
            request_limit: Arc::new(Limiter::new(config.request_rate, Duration::from_secs(60))),
            trust_proxy: config.trust_proxy,
            has_page,
            public_pages,
            origin_trial: config
                .origin_trial_token
                .as_deref()
                .and_then(|t| HeaderValue::from_str(t).ok()),
            insert_delay: Duration::ZERO,
        }
    }

    /// Makes every insert wait first, to test what happens after the body arrives.
    #[cfg(feature = "test-hooks")]
    #[must_use]
    pub fn with_insert_delay(mut self, delay: Duration) -> AppState {
        self.insert_delay = delay;
        self
    }
}

// Manual, so the token hash and the clock never reach a log.
impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("db", &self.db)
            .field("allow_never", &self.allow_never)
            .field("max_size", &self.max_size)
            .field("max_storage", &self.max_storage)
            .field("create_token", &self.create_token_hash.is_some())
            .field("trust_proxy", &self.trust_proxy)
            .finish_non_exhaustive()
    }
}

/// The client address after `X-Forwarded-For` handling, set by `limit_requests`.
#[derive(Clone, Copy, Debug)]
struct ClientIp(IpAddr);

pub fn router(state: AppState) -> Router {
    let max_size = state.max_size;
    let mut r = Router::new()
        .route("/", get(index))
        .route("/health", get(|| async { "ok" }))
        .route("/assets/{*file}", get(asset));
    for name in ROOT_FILES {
        r = r.route(
            &format!("/{name}"),
            get(move |headers: HeaderMap| async move { serve_asset(name, &headers) }),
        );
    }
    r.route("/{id}", get(page))
        .route(
            "/api/pastes",
            axum::routing::post(create).layer(DefaultBodyLimit::max(max_size)),
        )
        .route("/api/config", get(config))
        .route("/api/pastes/{id}/meta", get(meta))
        .route("/api/pastes/{id}", get(read).delete(delete))
        .route("/api/pastes/{id}/confirm", axum::routing::post(confirm))
        .fallback(|| async { error(StatusCode::NOT_FOUND, "Not found.") })
        .layer(middleware::from_fn_with_state(
            state.clone(),
            limit_requests,
        ))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Deletes expired pastes every 60 seconds.
pub async fn cleanup_loop(db: Db, clock: Clock) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        let now = clock();
        let res = db
            .run(move |c| {
                let n = db::delete_expired(c, now)?;
                if n > 0 {
                    db::checkpoint(c)?;
                }
                Ok(n)
            })
            .await;
        match res {
            Ok(0) => {}
            Ok(n) => eprintln!("cleanup: deleted {n} expired pastes"),
            Err(e) => eprintln!("cleanup failed: {e}"),
        }
    }
}

/// Connection limits for `serve`. The defaults follow docs/api.md.
#[derive(Clone, Copy, Debug)]
pub struct ServeOptions {
    /// Time a client has to send the request headers.
    pub header_timeout: Duration,
    /// Time a client has to send the whole request, body included, after its headers.
    pub request_timeout: Duration,
    /// A write that makes no progress for this long closes the connection.
    pub write_timeout: Duration,
    /// Open connections at most; more wait in the listen queue.
    pub max_connections: usize,
    /// Open connections per client address (IPv6 per /64); 0 means no cap.
    pub max_connections_per_ip: usize,
    /// Time open requests get to finish at shutdown before they are closed.
    pub shutdown_timeout: Duration,
}

impl Default for ServeOptions {
    fn default() -> ServeOptions {
        ServeOptions {
            header_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(120),
            write_timeout: Duration::from_secs(30),
            max_connections: 1024,
            max_connections_per_ip: 32,
            shutdown_timeout: Duration::from_secs(10),
        }
    }
}

impl ServeOptions {
    /// Behind a proxy every connection comes from the proxy, so the
    /// per-address cap is off.
    #[must_use]
    pub fn for_config(config: &Config) -> ServeOptions {
        let mut opts = ServeOptions::default();
        if config.trust_proxy > 0 {
            opts.max_connections_per_ip = 0;
        }
        opts
    }
}

/// Serves `app` over HTTP/1.1 until `shutdown` completes, then gives open
/// requests `shutdown_timeout` to finish and closes the rest.
/// Each request carries the socket address as `ConnectInfo`.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    opts: ServeOptions,
    shutdown: impl Future<Output = ()>,
) {
    use hyper_util::rt::{TokioIo, TokioTimer};

    let permits = Arc::new(Semaphore::new(opts.max_connections.max(1)));
    let per_ip = net::PerAddress::default();
    let graceful = hyper_util::server::graceful::GracefulShutdown::new();
    let mut tasks = tokio::task::JoinSet::new();
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(opts.header_timeout);
    tokio::pin!(shutdown);
    loop {
        while tasks.try_join_next().is_some() {}
        let permit = tokio::select! {
            p = permits.clone().acquire_owned() => p,
            () = &mut shutdown => break,
        };
        // The semaphore is never closed, so this only guards the type.
        let Ok(permit) = permit else { break };
        let accepted = tokio::select! {
            r = listener.accept() => r,
            () = &mut shutdown => break,
        };
        // Usually too many open files: wait for connections to close.
        let Ok((stream, peer)) = accepted else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let slot = if opts.max_connections_per_ip > 0 {
            match per_ip.take(limit::limit_key(peer.ip()), opts.max_connections_per_ip) {
                Some(slot) => Some(slot),
                // Dropping the stream closes it at once.
                None => continue,
            }
        } else {
            None
        };
        let _ = stream.set_nodelay(true);
        let app = app.clone();
        let svc =
            hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
                req.extensions_mut().insert(ConnectInfo(peer));
                let deadline = tokio::time::Instant::now() + opts.request_timeout;
                let req = req.map(|b| Body::new(net::DeadlineBody::new(b, deadline)));
                let mut app = app.clone();
                async move { tower_service::Service::call(&mut app, req).await }
            });
        let io = TokioIo::new(net::WriteTimeout::new(stream, opts.write_timeout));
        let conn = graceful.watch(builder.serve_connection(io, svc));
        tasks.spawn(async move {
            let _ = conn.await;
            drop(slot);
            drop(permit);
        });
    }
    drop(listener);
    let _ = tokio::time::timeout(opts.shutdown_timeout, graceful.shutdown()).await;
    tasks.shutdown().await;
}

/// The body did not arrive in time. The rest of it is never read, so close.
fn request_timeout() -> Response {
    let mut res = error(StatusCode::REQUEST_TIMEOUT, "The request took too long.");
    res.headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    res
}

async fn limit_requests(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    // Tests that call the router directly have no socket address.
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |c| c.0.ip());
    let ip = limit::client_ip(peer, req.headers(), st.trust_proxy);
    if let Err(wait) = st.request_limit.check(ip, Instant::now()) {
        return too_many(wait);
    }
    req.extensions_mut().insert(ClientIp(ip));
    next.run(req).await
}

fn too_many(wait: u64) -> Response {
    let mut res = error(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many requests. Try again later.",
    );
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(wait));
    res
}

async fn security_headers(req: Request, next: Next) -> Response {
    let is_api = req.uri().path().starts_with("/api/");
    let mut res = next.run(req).await;
    add_security_headers(res.headers_mut(), is_api);
    res
}

fn add_security_headers(h: &mut HeaderMap, is_api: bool) {
    let fixed = [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::STRICT_TRANSPORT_SECURITY, HSTS),
        (
            header::HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
        (
            header::HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        (
            header::HeaderName::from_static("permissions-policy"),
            PERMISSIONS_POLICY,
        ),
    ];
    for (name, value) in fixed {
        h.insert(name, HeaderValue::from_static(value));
    }
    if is_api {
        h.insert(x_robots_tag(), HeaderValue::from_static(NO_INDEX));
    }
    if is_api || !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

fn x_robots_tag() -> header::HeaderName {
    header::HeaderName::from_static("x-robots-tag")
}

fn error(status: StatusCode, msg: &str) -> Response {
    (status, axum::Json(json!({ "error": msg }))).into_response()
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "Paste not found.")
}

fn internal(e: &rusqlite::Error) -> Response {
    eprintln!("database error: {e}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error.")
}

fn valid_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Returns `None` if the OS random source fails.
fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).ok()?;
    Some(buf)
}

fn new_id() -> Option<String> {
    let mut id = String::with_capacity(ID_LEN);
    while id.len() < ID_LEN {
        for b in random_bytes::<16>()? {
            // 248 = 4 * 62: skip higher bytes so every character is equally likely.
            if b < 248
                && id.len() < ID_LEN
                && let Some(&c) = BASE62.get(usize::from(b % 62))
            {
                id.push(char::from(c));
            }
        }
    }
    Some(id)
}

fn sha256(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

fn accept_encoding(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
}

/// The page languages and their files. English comes first and is the default.
const ENGLISH: (&str, &str) = ("en", "index.html");
const LANGS: [(&str, &str); 3] = [ENGLISH, ("fr", "index.fr.html"), ("es", "index.es.html")];

/// The value of the first `bobine_lang` cookie that names a known language.
fn cookie_lang(headers: &HeaderMap) -> Option<usize> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(name, _)| *name == "bobine_lang")
        .find_map(|(_, value)| LANGS.iter().position(|(code, _)| *code == value.trim()))
}

/// The known language with the highest q in `Accept-Language`, by primary
/// subtag. Ties keep the header order, and `*` states no preference.
fn header_lang(headers: &HeaderMap) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for value in headers.get_all(header::ACCEPT_LANGUAGE) {
        let Ok(value) = value.to_str() else {
            continue;
        };
        for item in value.split(',') {
            let mut parts = item.split(';');
            let tag = parts.next().unwrap_or("").trim();
            let primary = tag.split('-').next().unwrap_or("");
            let Some(i) = LANGS
                .iter()
                .position(|(code, _)| primary.eq_ignore_ascii_case(code))
            else {
                continue;
            };
            let mut q = 1.0f32;
            for param in parts {
                if let Some((k, v)) = param.split_once('=')
                    && k.trim().eq_ignore_ascii_case("q")
                {
                    q = v.trim().parse().unwrap_or(0.0);
                }
            }
            if q > 0.0 && best.is_none_or(|(_, b)| q > b) {
                best = Some((i, q));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// Picks the page language: cookie, then `Accept-Language`, then English.
/// A language whose page is missing from the build falls back to English.
fn choose_lang(headers: &HeaderMap, has_page: [bool; 3]) -> usize {
    let i = cookie_lang(headers)
        .or_else(|| header_lang(headers))
        .unwrap_or(0);
    if has_page.get(i).copied().unwrap_or(false) {
        i
    } else {
        0
    }
}

fn html_page(st: &AppState, headers: &HeaderMap) -> Response {
    let i = choose_lang(headers, st.has_page);
    let (lang, file) = LANGS.get(i).copied().unwrap_or(ENGLISH);
    let mut res = if let Some(page) = st.public_pages.get(i).and_then(Option::as_ref) {
        (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, assets::CACHE_PAGE),
            ],
            page.clone(),
        )
            .into_response()
    } else {
        match assets::serve_embedded(file, accept_encoding(headers)) {
            Some(res) => res,
            None => {
                return error(
                    StatusCode::NOT_FOUND,
                    "The web page is missing from this build.",
                );
            }
        }
    };
    let h = res.headers_mut();
    h.insert(header::CONTENT_LANGUAGE, HeaderValue::from_static(lang));
    h.insert(
        header::VARY,
        HeaderValue::from_static("accept-encoding, accept-language, cookie"),
    );
    if let Some(t) = &st.origin_trial {
        h.insert(header::HeaderName::from_static("origin-trial"), t.clone());
    }
    res
}

async fn index(State(st): State<AppState>, headers: HeaderMap) -> Response {
    html_page(&st, &headers)
}

/// A paste link is the page, but search engines must not index it.
async fn page(State(st): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let mut res = if valid_id(&id) {
        html_page(&st, &headers)
    } else {
        error(StatusCode::NOT_FOUND, "Not found.")
    };
    res.headers_mut()
        .insert(x_robots_tag(), HeaderValue::from_static(NO_INDEX));
    res
}

fn serve_asset(name: &str, headers: &HeaderMap) -> Response {
    assets::serve_embedded(name, accept_encoding(headers))
        .unwrap_or_else(|| error(StatusCode::NOT_FOUND, "Not found."))
}

async fn asset(Path(file): Path<String>, headers: HeaderMap) -> Response {
    serve_asset(&file, &headers)
}

#[derive(Debug, PartialEq, Eq)]
struct CreateQuery {
    expires: i64,
    burn: bool,
    protected: bool,
}

fn flag(v: &str, msg: &'static str) -> Result<bool, &'static str> {
    match v {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(msg),
    }
}

/// Parses `expires` (required), `burn` and `protected` (optional, default 0).
fn parse_create_query(query: Option<&str>, allow_never: bool) -> Result<CreateQuery, &'static str> {
    let mut expires = None;
    let mut burn = false;
    let mut protected = false;
    for pair in query.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "expires" => {
                let n: i64 = v.parse().map_err(|_| "expires is not a valid choice.")?;
                if !EXPIRY_CHOICES.contains(&n) || (n == 0 && !allow_never) {
                    return Err("expires is not a valid choice.");
                }
                expires = Some(n);
            }
            "burn" => burn = flag(v, "burn must be 0 or 1.")?,
            "protected" => protected = flag(v, "protected must be 0 or 1.")?,
            _ => {}
        }
    }
    Ok(CreateQuery {
        expires: expires.ok_or("expires is required.")?,
        burn,
        protected,
    })
}

/// Returns `SHA-256(token)` if the `X-Read-Token` header holds 32 bytes in
/// canonical base64url without padding.
fn read_token_hash(headers: &HeaderMap) -> Option<Vec<u8>> {
    let token = headers.get("x-read-token")?.to_str().ok()?;
    if token.len() != 43 || URL_SAFE_NO_PAD.decode(token).ok()?.len() != 32 {
        return None;
    }
    Some(sha256(token.as_bytes()))
}

/// True when no create token is set, or `X-Create-Token` matches it.
/// Comparing hashes keeps the time the same whatever the given length.
fn create_token_ok(st: &AppState, headers: &HeaderMap) -> bool {
    let Some(want) = &st.create_token_hash else {
        return true;
    };
    let given = headers
        .get("x-create-token")
        .map_or(&b""[..], |v| v.as_bytes());
    bool::from(sha256(given).ct_eq(want))
}

fn storage_full() -> Response {
    error(StatusCode::INSUFFICIENT_STORAGE, "The server is full.")
}

/// Checks run in the order docs/api.md gives, and the body is read only
/// after the token and rate checks pass.
async fn create(State(st): State<AppState>, RawQuery(query): RawQuery, req: Request) -> Response {
    if !create_token_ok(&st, req.headers()) {
        return error(
            StatusCode::UNAUTHORIZED,
            "X-Create-Token is missing or wrong.",
        );
    }
    let ip = req
        .extensions()
        .get::<ClientIp>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |c| c.0);
    if let Err(wait) = st.create_limit.check(ip, Instant::now()) {
        return too_many(wait);
    }
    let q = match parse_create_query(query.as_deref(), st.allow_never) {
        Ok(v) => v,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    let Some(read_hash) = read_token_hash(req.headers()) else {
        return error(
            StatusCode::BAD_REQUEST,
            "X-Read-Token is missing or malformed.",
        );
    };
    let body = match Bytes::from_request(req, &()).await {
        Ok(b) => b,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error(StatusCode::PAYLOAD_TOO_LARGE, "The paste is too large.");
        }
        Err(e) if net::is_body_timeout(&e) => return request_timeout(),
        Err(_) => return error(StatusCode::BAD_REQUEST, "Could not read the request body."),
    };
    if st.max_storage > 0 {
        let used = match st.db.run(db::usage).await {
            Ok(n) => n,
            Err(e) => return internal(&e),
        };
        if used.saturating_add(body.len() as u64) > st.max_storage {
            return storage_full();
        }
    }
    if body.is_empty() {
        return error(StatusCode::BAD_REQUEST, "The paste is empty.");
    }
    store_paste(&st, q, body, read_hash).await
}

/// Inserts a checked paste as pending and builds the `201` answer.
async fn store_paste(st: &AppState, q: CreateQuery, body: Bytes, read_hash: Vec<u8>) -> Response {
    let CreateQuery {
        expires,
        burn,
        protected,
    } = q;
    let max_storage = st.max_storage;
    let insert_delay = st.insert_delay;

    // Ids are drawn before the insert: a taken id gets the next one.
    let (Some(token), Some(ids)) = (
        random_bytes::<32>(),
        (0..8).map(|_| new_id()).collect::<Option<Vec<_>>>(),
    ) else {
        eprintln!("the OS random source failed");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error.");
    };
    let token = URL_SAFE_NO_PAD.encode(token);
    let token_hash = sha256(token.as_bytes());
    let created_at = (st.clock)();
    let expires_at = (expires > 0).then_some(created_at + expires);

    let res = st
        .db
        .run(move |c| {
            if !insert_delay.is_zero() {
                std::thread::sleep(insert_delay);
            }
            for id in ids {
                let p = db::NewPaste {
                    id: &id,
                    data: &body,
                    burn,
                    protected,
                    created_at,
                    lifetime: expires,
                    token_hash: &token_hash,
                    read_hash: &read_hash,
                };
                match db::insert(c, &p, max_storage)? {
                    db::Insert::Done => return Ok(Some(Ok(id))),
                    db::Insert::Full => return Ok(Some(Err(()))),
                    db::Insert::IdTaken => {}
                }
            }
            Ok(None)
        })
        .await;
    match res {
        Ok(Some(Err(()))) => storage_full(),
        Ok(Some(Ok(id))) => (
            StatusCode::CREATED,
            axum::Json(json!({ "id": id, "delete_token": token, "expires_at": expires_at })),
        )
            .into_response(),
        Ok(None) => {
            eprintln!("could not find a free id after 8 tries");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error.")
        }
        Err(e) => internal(&e),
    }
}

async fn config(State(st): State<AppState>) -> Response {
    axum::Json(json!({
        "max_size": st.max_size,
        "allow_never": st.allow_never,
        "create_token_required": st.create_token_hash.is_some(),
    }))
    .into_response()
}

async fn meta(State(st): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let Some(read_hash) = read_token_hash(&headers) else {
        return not_found();
    };
    if !valid_id(&id) {
        return not_found();
    }
    let now = (st.clock)();
    match st.db.run(move |c| db::meta(c, &id, now, &read_hash)).await {
        Ok(Some(m)) => axum::Json(json!({
            "size": m.size,
            "burn": m.burn,
            "protected": m.protected,
            "created_at": m.created_at,
            "expires_at": m.expires_at,
        }))
        .into_response(),
        Ok(None) => not_found(),
        Err(e) => internal(&e),
    }
}

async fn read(State(st): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let Some(read_hash) = read_token_hash(&headers) else {
        return not_found();
    };
    if !valid_id(&id) {
        return not_found();
    }
    let now = (st.clock)();
    match st.db.run(move |c| db::read(c, &id, now, &read_hash)).await {
        Ok(Some((data, burned))) => {
            if burned {
                st.db.checkpoint_soon();
            }
            (
                [(header::CONTENT_TYPE, "application/octet-stream")],
                Body::from(data),
            )
                .into_response()
        }
        Ok(None) => not_found(),
        Err(e) => internal(&e),
    }
}

/// Confirms a new paste. Only its creator holds the delete token, so a paste
/// whose creator never got the response expires while still pending.
async fn confirm(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = headers.get("x-delete-token") else {
        return not_found();
    };
    if !valid_id(&id) {
        return not_found();
    }
    let given = sha256(token.as_bytes());
    let now = (st.clock)();
    let res = st
        .db
        .run(move |c| {
            let Some(stored) = db::token_hash(c, &id, now)? else {
                return Ok(false);
            };
            if !bool::from(stored.ct_eq(&given)) {
                return Ok(false);
            }
            db::confirm(c, &id, now, &stored)
        })
        .await;
    match res {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found(),
        Err(e) => internal(&e),
    }
}

async fn delete(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = headers.get("x-delete-token") else {
        return not_found();
    };
    if !valid_id(&id) {
        return not_found();
    }
    let given = sha256(token.as_bytes());
    let now = (st.clock)();
    let res = st
        .db
        .run(move |c| {
            let Some(stored) = db::token_hash(c, &id, now)? else {
                return Ok(false);
            };
            if !bool::from(stored.ct_eq(&given)) {
                return Ok(false);
            }
            db::delete(c, &id)
        })
        .await;
    match res {
        Ok(true) => {
            st.db.checkpoint_soon();
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => not_found(),
        Err(e) => internal(&e),
    }
}

#[cfg(test)]
// Tests may panic: a failed unwrap is a failed test.
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_base62_and_ten_chars() {
        for _ in 0..1000 {
            assert!(new_id().is_some_and(|id| valid_id(&id)));
        }
    }

    #[test]
    fn query_parsing() {
        let q = |expires, burn, protected| {
            Ok(CreateQuery {
                expires,
                burn,
                protected,
            })
        };
        assert_eq!(
            parse_create_query(Some("expires=3600&burn=1"), true),
            q(3600, true, false)
        );
        assert_eq!(
            parse_create_query(Some("expires=0"), true),
            q(0, false, false)
        );
        assert_eq!(
            parse_create_query(Some("expires=86400&protected=1"), true),
            q(86400, false, true)
        );
        assert!(parse_create_query(Some("expires=3600&protected=yes"), true).is_err());
        assert!(parse_create_query(Some("expires=0"), false).is_err());
        assert!(parse_create_query(Some("expires=60"), true).is_err());
        assert!(parse_create_query(Some("burn=1"), true).is_err());
        assert!(parse_create_query(Some("expires=3600&burn=2"), true).is_err());
        assert!(parse_create_query(None, true).is_err());
    }
}

#[cfg(test)]
// Tests may panic: a failed unwrap is a failed test.
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod public_url_tests {
    use super::*;

    #[test]
    fn public_url_is_checked_and_normalised() {
        assert_eq!(
            normalise_public_url(" https://bin.example.com/ "),
            Ok("https://bin.example.com".into())
        );
        assert_eq!(
            normalise_public_url("HTTP://bin.example.com:8080//"),
            Ok("http://bin.example.com:8080".into())
        );
        assert_eq!(
            normalise_public_url("https://example.com/bin"),
            Ok("https://example.com/bin".into())
        );
        for bad in [
            "bin.example.com",
            "ftp://bin.example.com",
            "https://",
            "https:///path",
            "https://bin.example.com/?x=1",
            "https://bin.example.com/#x",
            "https://bin.example.com/a b",
            "https://bin.example.com/\"><script>",
            "javascript:alert(1)",
        ] {
            assert!(normalise_public_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn origin_trial_token_must_be_sendable() {
        assert!(check_origin_trial_token("AbC+/09=").is_ok());
        for bad in ["a b", "tab\there", "caf\u{e9}", "new\nline"] {
            assert!(check_origin_trial_token(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn create_token_must_be_sendable() {
        assert!(check_create_token("correct horse").is_ok());
        for bad in ["pässword", " lead", "trail ", "tab\tin"] {
            assert!(check_create_token(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn public_tags_are_escaped() {
        let page = public_page(
            "<head><!--bobine:public--></head>",
            "https://x.test/a\"b<c>&'",
        )
        .unwrap();
        assert!(
            page.contains("href=\"https://x.test/a&quot;b&lt;c&gt;&amp;&#39;/\""),
            "{page}"
        );
        assert!(!page.contains(PUBLIC_MARKER));
        assert!(public_page("<head></head>", "https://x.test").is_none());
    }
}

#[cfg(test)]
// Tests may panic: a failed unwrap is a failed test.
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod lang_tests {
    use super::*;

    fn pick(cookie: Option<&str>, accept: Option<&str>, has: [bool; 3]) -> &'static str {
        let mut h = HeaderMap::new();
        if let Some(c) = cookie {
            h.insert(header::COOKIE, c.parse().unwrap());
        }
        if let Some(a) = accept {
            h.insert(header::ACCEPT_LANGUAGE, a.parse().unwrap());
        }
        LANGS[choose_lang(&h, has)].0
    }

    #[test]
    fn languages_are_chosen_in_order() {
        let all = [true; 3];
        assert_eq!(pick(None, None, all), "en");
        assert_eq!(pick(Some("bobine_lang=es"), Some("fr"), all), "es");
        assert_eq!(pick(Some("a=1; bobine_lang=fr; b=2"), None, all), "fr");
        // An unknown cookie value is ignored.
        assert_eq!(pick(Some("bobine_lang=de"), Some("es"), all), "es");
        assert_eq!(pick(Some("bobine_lang=FR"), None, all), "en");
        assert_eq!(pick(None, Some("es;q=0.5, fr;q=0.9"), all), "fr");
        assert_eq!(pick(None, Some("fr-CA,en;q=0.8"), all), "fr");
        assert_eq!(pick(None, Some("ES-mx"), all), "es");
        // Ties keep the header order.
        assert_eq!(pick(None, Some("es;q=0.7, fr;q=0.7"), all), "es");
        assert_eq!(pick(None, Some("de, it;q=0.9"), all), "en");
        assert_eq!(pick(None, Some("*"), all), "en");
        assert_eq!(pick(None, Some("de, *;q=0.5, fr;q=0.1"), all), "fr");
        assert_eq!(pick(None, Some("fr;q=0, es;q=bad"), all), "en");
        assert_eq!(pick(None, Some("de, en;q=0.5, fr;q=0.4"), all), "en");
    }

    #[test]
    fn missing_pages_fall_back_to_english() {
        let no_fr = [true, false, true];
        assert_eq!(pick(Some("bobine_lang=fr"), None, no_fr), "en");
        assert_eq!(pick(None, Some("fr"), no_fr), "en");
        assert_eq!(pick(None, Some("es"), no_fr), "es");
    }
}
