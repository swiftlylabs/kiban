use std::any::Any;
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, header};
use axum::serve::Listener;
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::server::graceful::{GracefulShutdown, Watcher};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;

use crate::middleware::Tls;
use crate::{App, Peer};

/// Resolves on Ctrl+C, or SIGTERM on Unix.
pub async fn shutdown_signal() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate =
            signal(SignalKind::terminate()).expect("the SIGTERM handler can be installed");
        tokio::select! {
            () = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    interrupt.await;
}

// A socket file left by a crash is replaced. A live socket or another file is not.
#[cfg(unix)]
async fn unix_listener(path: &str) -> io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::FileTypeExt;
    use tokio::net::{UnixListener, UnixStream};

    let error = match UnixListener::bind(path) {
        Ok(listener) => return Ok(listener),
        Err(error) => error,
    };
    let stale = UnixStream::connect(path).await.is_err()
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket());
    if !stale || std::fs::remove_file(path).is_err() {
        return Err(error);
    }
    UnixListener::bind(path)
}

async fn connection<I>(
    app: App,
    io: I,
    peer: Option<SocketAddr>,
    http2: Option<bool>,
    header_timeout: Duration,
    watcher: Watcher,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = tower::service_fn(move |request: axum::http::Request<Incoming>| {
        let app = app.clone();
        async move {
            let mut request = request.map(Body::new);
            if let Some(peer) = peer {
                request.extensions_mut().insert(Peer(peer));
            }
            if http2.is_some() {
                request.extensions_mut().insert(Tls);
            }
            // HTTP/2 names the host in `:authority`, so everything else can rely on `Host`.
            if !request.headers().contains_key(header::HOST)
                && let Some(authority) = request.uri().authority()
                && let Ok(host) = HeaderValue::from_str(authority.as_str())
            {
                request.headers_mut().insert(header::HOST, host);
            }
            Ok::<_, Infallible>(app.handle(request).await)
        }
    });
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(header_timeout);
    builder
        .http2()
        .timer(TokioTimer::new())
        .keep_alive_interval(Some(Duration::from_secs(20)))
        .keep_alive_timeout(Duration::from_secs(20));
    // Choosing the version up front leaves no untimed wait for a preface.
    let builder = if http2 == Some(true) {
        builder.http2_only()
    } else {
        builder.http1_only()
    };
    let connection = builder
        .serve_connection_with_upgrades(TokioIo::new(io), TowerToHyperService::new(service))
        .into_owned();
    // A client that goes away is not an error worth reporting.
    let _ = watcher.watch(connection).await;
}

impl App {
    /// Serves on `host:port`, or on a Unix socket as `unix:/path`, until Ctrl+C or SIGTERM.
    pub async fn run(self, address: &str) -> io::Result<()> {
        self.run_until(address, shutdown_signal()).await
    }

    pub async fn run_until(
        self,
        address: &str,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()> {
        if let Some(path) = address.strip_prefix("unix:") {
            #[cfg(unix)]
            {
                let listener = unix_listener(path).await?;
                return self.serve(listener, shutdown).await;
            }
            #[cfg(not(unix))]
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("Unix sockets such as {path:?} need Unix"),
            ));
        }
        let listener = TcpListener::bind(address).await?;
        self.serve(listener, shutdown).await
    }

    /// Serves a listener you made, such as one on port 0. When `shutdown` resolves it keeps
    /// accepting for the shutdown delay, then lets requests finish within the shutdown timeout.
    pub async fn serve<L>(
        self,
        mut listener: L,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()>
    where
        L: Listener,
    {
        let acceptor = self.tls.clone().map(|config| {
            let mut config = ServerConfig::clone(&config);
            if config.alpn_protocols.is_empty() {
                config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
            }
            TlsAcceptor::from(Arc::new(config))
        });
        let graceful = GracefulShutdown::new();
        let mut connections = JoinSet::new();
        let mut stop_at: Option<Instant> = None;
        tokio::pin!(shutdown);
        loop {
            let deadline = stop_at.unwrap_or_else(Instant::now);
            tokio::select! {
                (io, address) = listener.accept() => {
                    let peer = (&address as &dyn Any).downcast_ref::<SocketAddr>().copied();
                    let app = self.clone();
                    let watcher = graceful.watcher();
                    let timeout = self.header_timeout;
                    match acceptor.clone() {
                        None => {
                            connections.spawn(connection(app, io, peer, None, timeout, watcher));
                        }
                        Some(acceptor) => {
                            connections.spawn(async move {
                                let handshake = tokio::time::timeout(timeout, acceptor.accept(io));
                                if let Ok(Ok(stream)) = handshake.await {
                                    let http2 = stream.get_ref().1.alpn_protocol() == Some(b"h2");
                                    connection(app, stream, peer, Some(http2), timeout, watcher).await;
                                }
                            });
                        }
                    }
                }
                () = &mut shutdown, if stop_at.is_none() => {
                    self.draining.store(true, Ordering::Relaxed);
                    stop_at = Some(Instant::now() + self.shutdown_delay);
                }
                () = tokio::time::sleep_until(deadline), if stop_at.is_some() => break,
                Some(_) = connections.join_next() => {}
            }
        }
        drop(listener);
        let finished = tokio::time::timeout(self.shutdown_timeout, graceful.shutdown()).await;
        self.logger().flush();
        finished.map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "requests were still running after the shutdown timeout",
            )
        })
    }
}
