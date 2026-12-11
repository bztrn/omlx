// SPDX-License-Identifier: Apache-2.0
//! Client-facing listeners: accept, terminate TLS, hand each request to its owner.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpSocket, TcpStream, lookup_host};
use tokio_rustls::TlsAcceptor;
use tracing::{debug, warn};

use crate::headers::{PeerInfo, Scheme};
use crate::proxy::{ProxyBody, Upstream, json_error};
use crate::routes::{self, Owner, RouteRule};

// uvicorn's default, so as many clients can wait while the engine host starts.
const BACKLOG: u32 = 2048;

/// Decides who answers a request and gets the answer.
#[derive(Clone, Debug)]
pub struct FrontDoor {
    upstream: Upstream,
    rules: &'static [RouteRule],
}

impl FrontDoor {
    pub fn new(upstream: Upstream, rules: &'static [RouteRule]) -> Self {
        Self { upstream, rules }
    }

    pub async fn handle(&self, request: Request<Incoming>, info: PeerInfo) -> Response<ProxyBody> {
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
        tokio::spawn(async move {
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
            let stream = acceptor.accept(stream).await?;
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

async fn serve<S>(stream: S, info: PeerInfo, door: Arc<FrontDoor>) -> hyper::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |request| {
        let door = door.clone();
        async move { Ok::<_, Infallible>(door.handle(request, info).await) }
    });
    http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await
}
