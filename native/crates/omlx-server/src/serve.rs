// SPDX-License-Identifier: Apache-2.0
//! Client-facing listeners: accept, terminate TLS, hand each request to its owner.

use std::convert::Infallible;
use std::future::pending;
use std::io;
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use http::{Request, Response, StatusCode};
use http_body::{Body, Frame, SizeHint};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use percent_encoding::percent_decode_str;
use pin_project_lite::pin_project;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpSocket, TcpStream, lookup_host};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::headers::{PeerInfo, Scheme};
use crate::proxy::{ProxyBody, Upstream, json_error, origin_form};
use crate::routes::{self, Owner, RouteRule};

// uvicorn's default, so as many clients can wait while the engine host starts.
const BACKLOG: u32 = 2048;

/// How long a client connection may take for each stage before it is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// From the start of reading a request head until it is complete.
    pub header_read: Duration,
    /// Without a request after the last response ended; uvicorn's `timeout_keep_alive`.
    pub keep_alive: Duration,
    /// From accepting a TLS connection until its handshake is done.
    pub tls_handshake: Duration,
}

impl Default for Timeouts {
    /// hyper's header read timeout, uvicorn's default keep-alive timeout (the Python
    /// server does not change it) and asyncio's default TLS handshake timeout.
    fn default() -> Self {
        Self {
            header_read: Duration::from_secs(30),
            keep_alive: Duration::from_secs(5),
            tls_handshake: Duration::from_secs(60),
        }
    }
}

/// Decides who answers a request and gets the answer.
#[derive(Clone, Debug)]
pub struct FrontDoor {
    upstream: Upstream,
    rules: &'static [RouteRule],
    timeouts: Timeouts,
    shutdown: CancellationToken,
    connections: Arc<watch::Sender<usize>>,
}

/// Counts one client connection as open until it is dropped.
struct Open(Arc<watch::Sender<usize>>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

impl FrontDoor {
    pub fn new(upstream: Upstream, rules: &'static [RouteRule]) -> Self {
        Self {
            upstream,
            rules,
            timeouts: Timeouts::default(),
            shutdown: CancellationToken::new(),
            connections: Arc::new(watch::Sender::new(0)),
        }
    }

    /// Ask every client connection to close: an idle one closes at once, a busy one
    /// after the response in flight.
    pub fn shut_down(&self) {
        self.shutdown.cancel();
    }

    /// Resolve once no client connection is open.
    pub async fn closed(&self) {
        let mut count = self.connections.subscribe();
        let _ = count.wait_for(|open| *open == 0).await;
    }

    fn open(&self) -> Open {
        self.connections.send_modify(|count| *count += 1);
        Open(self.connections.clone())
    }

    /// Use `timeouts` for client connections instead of the defaults.
    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub async fn handle(
        &self,
        mut request: Request<Incoming>,
        info: PeerInfo,
    ) -> Response<ProxyBody> {
        let Some(target) = origin_form(request.uri()) else {
            return json_error(StatusCode::BAD_REQUEST, "Bad Request");
        };
        *request.uri_mut() = target;
        // The engine host matches routes on the decoded path, so the checks here do too.
        let path = percent_decode_str(request.uri().path()).decode_utf8_lossy();
        if path == "/_engine" || path.starts_with("/_engine/") {
            return json_error(StatusCode::NOT_FOUND, "Not Found");
        }
        match routes::owner(self.rules, request.method(), &path) {
            Owner::Python | Owner::Shadow => self.upstream.forward(request, info).await,
            Owner::Native => json_error(StatusCode::NOT_IMPLEMENTED, "Not Implemented"),
        }
    }
}

/// Bind a listening socket on `address` (`host:port`). A host name binds its IPv4
/// address when it has one, as the Python server does.
pub async fn bind(address: &str) -> io::Result<TcpListener> {
    let candidates: Vec<SocketAddr> = lookup_host(address).await?.collect();
    let target = candidates
        .iter()
        .find(|candidate| candidate.is_ipv4())
        .or(candidates.first())
        .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "no address to bind"))?;
    let socket = match target {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    socket.set_reuseaddr(true)?;
    socket.bind(*target)?;
    socket.listen(BACKLOG)
}

/// Accept connections until the task is aborted.
pub async fn accept(listener: TcpListener, tls: Option<TlsAcceptor>, door: Arc<FrontDoor>) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                warn!(%error, "accept failed");
                // Out of descriptors: give running requests time to release some.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let (tls, door) = (tls.clone(), door.clone());
        let open = door.open();
        tokio::spawn(async move {
            let _open = open;
            if let Err(error) = connection(stream, tls, door).await {
                debug!(%error, "connection ended");
            }
        });
    }
}

async fn connection(
    stream: TcpStream,
    tls: Option<TlsAcceptor>,
    door: Arc<FrontDoor>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    stream.set_nodelay(true)?;
    let (peer, local) = (stream.peer_addr()?, stream.local_addr()?);
    match tls {
        None => {
            serve(
                stream,
                PeerInfo {
                    peer,
                    local,
                    scheme: Scheme::Http,
                },
                door,
            )
            .await?
        }
        Some(acceptor) => {
            let handshake = acceptor.accept(stream);
            let stream = tokio::select! {
                accepted = tokio::time::timeout(door.timeouts.tls_handshake, handshake) => accepted??,
                () = door.shutdown.cancelled() => return Ok(()),
            };
            serve(
                stream,
                PeerInfo {
                    peer,
                    local,
                    scheme: Scheme::Https,
                },
                door,
            )
            .await?;
        }
    }
    Ok(())
}

/// The requests of one client connection: how many are being answered, and how many began.
#[derive(Clone, Copy, Debug, Default)]
struct Activity {
    answering: usize,
    begun: u64,
}

/// Counts one request as being answered until its response body is dropped.
struct Answering(Arc<watch::Sender<Activity>>);

impl Answering {
    fn begin(activity: &Arc<watch::Sender<Activity>>) -> Self {
        activity.send_modify(|state| {
            state.answering += 1;
            state.begun += 1;
        });
        Self(activity.clone())
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.send_modify(|state| state.answering -= 1);
    }
}

pin_project! {
    struct Answer<B> {
        #[pin]
        body: B,
        answering: Answering,
    }
}

impl<B: Body> Body for Answer<B> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.project().body.poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Resolve once no request has begun for `limit` after the last response ended.
/// Before the first request the header read timeout applies instead, as with uvicorn.
async fn idle(mut activity: watch::Receiver<Activity>, limit: Duration) {
    loop {
        let quiet = activity
            .wait_for(|state| state.begun > 0 && state.answering == 0)
            .await
            .map(|state| state.begun);
        let Ok(begun) = quiet else {
            return pending().await;
        };
        let next = activity.wait_for(|state| state.begun != begun);
        if tokio::time::timeout(limit, next).await.is_err() {
            return;
        }
    }
}

async fn serve<S>(stream: S, info: PeerInfo, door: Arc<FrontDoor>) -> hyper::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let activity = Arc::new(watch::Sender::new(Activity::default()));
    let idle = idle(activity.subscribe(), door.timeouts.keep_alive);
    let (timeouts, shutdown) = (door.timeouts, door.shutdown.clone());
    let service = service_fn(move |request| {
        let door = door.clone();
        let answering = Answering::begin(&activity);
        async move {
            let response = door.handle(request, info).await;
            Ok::<_, Infallible>(response.map(|body| Answer { body, answering }))
        }
    });
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(timeouts.header_read);
    let mut connection = pin!(
        builder
            .serve_connection(TokioIo::new(stream), service)
            .with_upgrades()
    );
    tokio::select! {
        result = connection.as_mut() => return result,
        () = idle => {}
        () = shutdown.cancelled() => {}
    }
    // Closes the connection now if it is idle, or after the response being written.
    connection.as_mut().graceful_shutdown();
    connection.await
}
