// Tests may panic: a failed unwrap is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Tests over a real socket: timeouts, the connection cap and client addresses.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bobine::{AppState, Config, Db, ServeOptions, router};
use tempfile::TempDir;

struct Server {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    dir: TempDir,
}

impl Server {
    fn rows(&self) -> i64 {
        let conn = rusqlite::Connection::open(self.dir.path().join("bobine.db")).unwrap();
        conn.query_row("SELECT count(*) FROM pastes", [], |r| r.get(0))
            .unwrap()
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        tokio::time::timeout(Duration::from_secs(5), self.task)
            .await
            .expect("the server did not stop")
            .unwrap();
    }
}

async fn start(opts: ServeOptions, change: impl FnOnce(&mut Config)) -> Server {
    start_with(opts, change, Duration::ZERO).await
}

async fn start_with(
    opts: ServeOptions,
    change: impl FnOnce(&mut Config),
    insert_delay: Duration,
) -> Server {
    let tmp = std::env::var_os("BOBINE_TEST_TMP").map_or_else(std::env::temp_dir, Into::into);
    let dir = TempDir::new_in(tmp).unwrap();
    let mut config = Config {
        data: dir.path().to_path_buf(),
        create_rate: 0,
        request_rate: 0,
        ..Config::default()
    };
    change(&mut config);
    let db = Db::open(&config.data).unwrap();
    let state = AppState::new(db, Arc::new(|| 1_800_000_000), &config);
    let app = router(state.with_insert_delay(insert_delay));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(bobine::serve(listener, app, opts, async {
        let _ = rx.await;
    }));
    Server {
        addr,
        stop: Some(tx),
        task,
        dir,
    }
}

/// Runs blocking socket code off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

/// Reads until the server closes the socket, or `limit` passes.
/// Returns what was read and whether the socket was closed.
fn read_until_close(s: &mut TcpStream, limit: Duration) -> (Vec<u8>, bool) {
    // macOS refuses this with EINVAL once the peer has closed the socket.
    if s.set_read_timeout(Some(limit)).is_err() {
        return (Vec::new(), true);
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match s.read(&mut buf) {
            Ok(0) => return (out, true),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
                ) =>
            {
                return (out, true);
            }
            Err(_) => return (out, false),
        }
    }
}

fn get_health(addr: SocketAddr) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let (out, _) = read_until_close(&mut s, Duration::from_secs(5));
    String::from_utf8_lossy(&out).into_owned()
}

fn short_timeouts() -> ServeOptions {
    ServeOptions {
        header_timeout: Duration::from_millis(500),
        request_timeout: Duration::from_millis(800),
        ..ServeOptions::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_headers_are_cut_off() {
    let srv = start(short_timeouts(), |_| {}).await;
    let addr = srv.addr;
    let (elapsed, out, closed) = blocking(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let t0 = Instant::now();
        // Part of the headers, then nothing.
        s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\n").unwrap();
        let (out, closed) = read_until_close(&mut s, Duration::from_secs(5));
        (t0.elapsed(), out, closed)
    })
    .await;
    assert!(closed, "the server kept a slow client");
    assert!(
        elapsed >= Duration::from_millis(400) && elapsed < Duration::from_secs(3),
        "{elapsed:?}"
    );
    // No response was sent for the unfinished request.
    assert!(!String::from_utf8_lossy(&out).contains("200 OK"));

    // A client that trickles header bytes is still cut off at the deadline.
    let (elapsed, closed) = blocking(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let t0 = Instant::now();
        s.write_all(b"GET /health HTTP/1.1\r\n").unwrap();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            if s.write_all(b"X-A: b\r\n").is_err() {
                break;
            }
        }
        let (_, closed) = read_until_close(&mut s, Duration::from_secs(5));
        (t0.elapsed(), closed)
    })
    .await;
    assert!(closed);
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");

    // A normal client still gets an answer.
    let res = blocking(move || get_health(addr)).await;
    assert!(res.starts_with("HTTP/1.1 200 OK"), "{res}");
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_body_gets_408() {
    let srv = start(short_timeouts(), |_| {}).await;
    let addr = srv.addr;
    let res = blocking(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let token = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
        let head = format!(
            "POST /api/pastes?expires=3600 HTTP/1.1\r\nHost: x\r\nX-Read-Token: {token}\r\n\
             Content-Type: application/octet-stream\r\nContent-Length: 100\r\n\r\n0123456789"
        );
        s.write_all(head.as_bytes()).unwrap();
        let (out, closed) = read_until_close(&mut s, Duration::from_secs(5));
        (String::from_utf8_lossy(&out).into_owned(), closed)
    })
    .await;
    assert!(res.0.starts_with("HTTP/1.1 408"), "{}", res.0);
    assert!(
        res.0
            .to_ascii_lowercase()
            .contains("content-security-policy")
    );
    assert!(res.1, "the connection should close after a timeout");
    assert_eq!(
        srv.rows(),
        0,
        "a body that came too late must not be stored"
    );
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extra_connections_wait_for_a_free_slot() {
    let opts = ServeOptions {
        max_connections: 1,
        ..ServeOptions::default()
    };
    let srv = start(opts, |_| {}).await;
    let addr = srv.addr;
    blocking(move || {
        // The first connection holds the only slot.
        let mut first = TcpStream::connect(addr).unwrap();
        first
            .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let mut second = TcpStream::connect(addr).unwrap();
        second
            .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let (out, _) = read_until_close(&mut second, Duration::from_millis(500));
        assert!(out.is_empty(), "the second connection was served too early");
        drop(first);
        let (out, closed) = read_until_close(&mut second, Duration::from_secs(5));
        assert!(closed);
        assert!(out.starts_with(b"HTTP/1.1 200 OK"));
    })
    .await;
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_socket_address_is_the_client() {
    let srv = start(ServeOptions::default(), |c| c.request_rate = 2).await;
    let addr = srv.addr;
    let answers = blocking(move || (0..3).map(|_| get_health(addr)).collect::<Vec<_>>()).await;
    assert!(answers[0].starts_with("HTTP/1.1 200 OK"));
    assert!(answers[1].starts_with("HTTP/1.1 200 OK"));
    assert!(answers[2].starts_with("HTTP/1.1 429"), "{}", answers[2]);
    assert!(answers[2].to_ascii_lowercase().contains("retry-after: 30"));
    srv.stop().await;
}

const TOKEN: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

/// Creates a paste of `size` bytes over the socket and returns its id.
fn create_paste(addr: SocketAddr, size: usize) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    let head = format!(
        "POST /api/pastes?expires=3600 HTTP/1.1\r\nHost: x\r\nX-Read-Token: {TOKEN}\r\n\
         Connection: close\r\nContent-Length: {size}\r\n\r\n"
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(&vec![b'z'; size]).unwrap();
    let (out, _) = read_until_close(&mut s, Duration::from_secs(10));
    let text = String::from_utf8_lossy(&out).into_owned();
    assert!(text.starts_with("HTTP/1.1 201"), "{text}");
    let (_, json) = text.split_once("\r\n\r\n").unwrap();
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    let id = v["id"].as_str().unwrap().to_owned();
    let token = v["delete_token"].as_str().unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    let req = format!(
        "POST /api/pastes/{id}/confirm HTTP/1.1\r\nHost: x\r\nX-Delete-Token: {token}\r\n\
         Connection: close\r\nContent-Length: 0\r\n\r\n"
    );
    s.write_all(req.as_bytes()).unwrap();
    let (out, _) = read_until_close(&mut s, Duration::from_secs(5));
    assert!(
        out.starts_with(b"HTTP/1.1 204"),
        "{}",
        String::from_utf8_lossy(&out)
    );
    id
}

/// Asks for a paste with a tiny receive buffer and never reads the answer.
async fn stalled_reader(addr: SocketAddr, id: &str) -> TcpStream {
    let sock = tokio::net::TcpSocket::new_v4().unwrap();
    sock.set_recv_buffer_size(4096).unwrap();
    let mut s = sock.connect(addr).await.unwrap().into_std().unwrap();
    s.set_nonblocking(false).unwrap();
    let req = format!("GET /api/pastes/{id} HTTP/1.1\r\nHost: x\r\nX-Read-Token: {TOKEN}\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    s
}

/// True when a `GET /health` on a new connection is answered within `limit`.
fn health_within(addr: SocketAddr, limit: Duration) -> bool {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let (out, _) = read_until_close(&mut s, limit);
    out.starts_with(b"HTTP/1.1 200 OK")
}

// Bigger than every socket buffer between the server and a stalled client.
const BIG: usize = 9 * 1024 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_stops_reading_is_dropped() {
    let opts = ServeOptions {
        write_timeout: Duration::from_millis(500),
        max_connections: 1,
        ..ServeOptions::default()
    };
    let srv = start(opts, |_| {}).await;
    let addr = srv.addr;
    let id = blocking(move || create_paste(addr, BIG)).await;
    let stalled = stalled_reader(addr, &id).await;
    // The stalled client holds the only slot for now.
    assert!(!blocking(move || health_within(addr, Duration::from_millis(300))).await);
    // After the write timeout the slot is free again.
    let t0 = Instant::now();
    assert!(
        blocking(move || health_within(addr, Duration::from_secs(5))).await,
        "the stalled client kept its slot"
    );
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    drop(stalled);
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_finishes_with_a_stalled_client() {
    let opts = ServeOptions {
        write_timeout: Duration::from_secs(60),
        shutdown_timeout: Duration::from_millis(500),
        ..ServeOptions::default()
    };
    let srv = start(opts, |_| {}).await;
    let addr = srv.addr;
    let id = blocking(move || create_paste(addr, BIG)).await;
    let _stalled = stalled_reader(addr, &id).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t0 = Instant::now();
    srv.stop().await;
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
}

/// Opens `n` idle connections and returns them.
fn open_idle(addr: SocketAddr, n: usize) -> Vec<TcpStream> {
    (0..n).map(|_| TcpStream::connect(addr).unwrap()).collect()
}

/// True when the server closes `s` within a short time.
fn closed_soon(s: &mut TcpStream) -> bool {
    let (_, closed) = read_until_close(s, Duration::from_millis(500));
    closed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_address_gets_32_connections_without_a_proxy() {
    let config = Config::default();
    let srv = start(ServeOptions::for_config(&config), |_| {}).await;
    let addr = srv.addr;
    blocking(move || {
        let mut open = open_idle(addr, 32);
        std::thread::sleep(Duration::from_millis(200));
        let mut extra = TcpStream::connect(addr).unwrap();
        assert!(closed_soon(&mut extra), "the 33rd connection stayed open");
        // The first ones are still served.
        open[0]
            .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let (out, _) = read_until_close(&mut open[0], Duration::from_secs(5));
        assert!(out.starts_with(b"HTTP/1.1 200 OK"));
        // Closing one frees its slot.
        open.remove(0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(health_within(addr, Duration::from_secs(5)));
    })
    .await;
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_per_address_cap_behind_a_proxy() {
    let config = Config {
        trust_proxy: 1,
        ..Config::default()
    };
    let srv = start(ServeOptions::for_config(&config), |c| c.trust_proxy = 1).await;
    let addr = srv.addr;
    blocking(move || {
        let _open = open_idle(addr, 40);
        std::thread::sleep(Duration::from_millis(200));
        assert!(health_within(addr, Duration::from_secs(5)));
    })
    .await;
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_body_that_arrives_in_time_is_stored_even_if_the_insert_is_slow() {
    let opts = ServeOptions {
        request_timeout: Duration::from_millis(800),
        ..ServeOptions::default()
    };
    let srv = start_with(opts, |_| {}, Duration::from_millis(1500)).await;
    let addr = srv.addr;
    let (res, elapsed) = blocking(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let t0 = Instant::now();
        let head = format!(
            "POST /api/pastes?expires=3600 HTTP/1.1\r\nHost: x\r\nX-Read-Token: {TOKEN}\r\n\
             Connection: close\r\nContent-Length: 10\r\n\r\n01234"
        );
        s.write_all(head.as_bytes()).unwrap();
        // The rest of the body comes just before the deadline.
        std::thread::sleep(Duration::from_millis(600));
        s.write_all(b"56789").unwrap();
        let (out, _) = read_until_close(&mut s, Duration::from_secs(10));
        (String::from_utf8_lossy(&out).into_owned(), t0.elapsed())
    })
    .await;
    assert!(res.starts_with("HTTP/1.1 201"), "{res}");
    // The answer came after the deadline: the insert ran past it.
    assert!(elapsed > Duration::from_millis(1500), "{elapsed:?}");
    assert_eq!(srv.rows(), 1);
    srv.stop().await;
}
