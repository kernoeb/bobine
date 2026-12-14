use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::process::ExitCode;
use std::time::Duration;

use bobine::{AppState, Config, Db, ServeOptions, cleanup_loop, router, system_clock};

fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bobine: {e}");
            return ExitCode::FAILURE;
        }
    };
    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve(config),
        Some("healthcheck") => healthcheck(&config),
        Some(other) => {
            eprintln!("bobine: unknown command {other:?}. Use no argument, or `healthcheck`.");
            ExitCode::FAILURE
        }
    }
}

fn serve(config: Config) -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("bobine: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bobine: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(config: Config) -> Result<(), String> {
    let db = Db::open(&config.data)
        .map_err(|e| format!("cannot open the database in {}: {e}", config.data.display()))?;
    let clock = system_clock();
    let app = router(AppState::new(db.clone(), clock.clone(), &config));
    let listener = tokio::net::TcpListener::bind(&config.addr)
        .await
        .map_err(|e| format!("cannot listen on {}: {e}", config.addr))?;
    tokio::spawn(cleanup_loop(db, clock));
    let limit = |n: u32| {
        if n == 0 {
            "off".to_owned()
        } else {
            n.to_string()
        }
    };
    eprintln!(
        "bobine {} listening on {} (data: {}, max size: {} bytes, max storage: {} bytes, \
         never expires: {}, create token: {}, create rate: {}/h, request rate: {}/min, \
         trusted proxies: {}, public URL: {}, origin trial: {})",
        env!("CARGO_PKG_VERSION"),
        config.addr,
        config.data.display(),
        config.max_size,
        config.max_storage,
        config.allow_never,
        if config.create_token.is_some() {
            "on"
        } else {
            "off"
        },
        limit(config.create_rate),
        limit(config.request_rate),
        config.trust_proxy,
        config.public_url.as_deref().unwrap_or("none"),
        if config.origin_trial_token.is_some() {
            "on"
        } else {
            "off"
        },
    );
    bobine::serve(
        listener,
        app,
        ServeOptions::for_config(&config),
        shutdown_signal(),
    )
    .await;
    eprintln!("bobine stopped");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
    eprintln!("bobine: shutting down");
}

/// Sends `GET /health` to the local server with a raw TCP request, so a
/// scratch image needs no curl.
fn healthcheck(config: &Config) -> ExitCode {
    let timeout = Duration::from_secs(3);
    let check = || -> std::io::Result<bool> {
        // A wildcard address cannot be dialled, so use the loopback of its family.
        let mut addr = config.addr.to_socket_addrs()?.next().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "BOBINE_ADDR has no address")
        })?;
        if addr.ip().is_unspecified() {
            addr.set_ip(match addr {
                SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        let mut s = TcpStream::connect_timeout(&addr, timeout)?;
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
        let mut buf = Vec::new();
        s.take(4096).read_to_end(&mut buf)?;
        Ok(buf.starts_with(b"HTTP/1.1 200 ") || buf.starts_with(b"HTTP/1.0 200 "))
    };
    match check() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("bobine: health check got a bad answer");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("bobine: health check failed: {e}");
            ExitCode::FAILURE
        }
    }
}
