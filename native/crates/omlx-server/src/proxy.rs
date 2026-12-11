// SPDX-License-Identifier: Apache-2.0
//! Streamed reverse proxy to an engine host on a Unix socket.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{CONTENT_TYPE, HOST, HeaderValue};
use http::{Method, Request, Response, StatusCode, Uri};
use http_body::{Body, Frame, SizeHint};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use pin_project_lite::pin_project;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tracing::debug;

use crate::headers::{self, PeerInfo};

/// The body of every response the front door writes.
pub type ProxyBody = BoxBody<Bytes, hyper::Error>;

/// How long one health probe may take, from connect to the response head.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);

/// An engine host that speaks HTTP/1.1 on a Unix socket.
#[derive(Clone, Debug)]
pub struct Upstream {
    socket: Arc<Path>,
    health_timeout: Duration,
}

/// Closes the upstream connection when the request it carries is dropped.
struct Connection(JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pin_project! {
    struct Tied<B> {
        #[pin]
        body: B,
        connection: Connection,
    }
}

impl<B: Body> Body for Tied<B> {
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

impl Upstream {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: Arc::from(socket.into()),
            health_timeout: HEALTH_TIMEOUT,
        }
    }

    /// Bound each health probe by `limit` instead of [`HEALTH_TIMEOUT`].
    pub fn with_health_timeout(mut self, limit: Duration) -> Self {
        self.health_timeout = limit;
        self
    }

    /// Forward one request, whose target is in origin form, and stream the answer
    /// back. Each request gets its own connection, which closes as soon as the client
    /// goes away, so the engine host sees the disconnect.
    pub async fn forward(
        &self,
        mut request: Request<Incoming>,
        info: PeerInfo,
    ) -> Response<ProxyBody> {
        let upgrade =
            headers::is_upgrade(request.headers()).then(|| hyper::upgrade::on(&mut request));
        headers::prepare_request(request.headers_mut(), &info);

        let Ok((mut sender, connection)) = self.connect().await else {
            return bad_gateway();
        };
        let Ok(mut response) = sender.send_request(request).await else {
            return bad_gateway();
        };
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            let Some(client) = upgrade else {
                return bad_gateway();
            };
            let host = hyper::upgrade::on(&mut response);
            tokio::spawn(async move {
                let _connection = connection;
                if let (Ok(client), Ok(host)) = tokio::join!(client, host) {
                    tunnel(TokioIo::new(client), TokioIo::new(host)).await;
                }
            });
            return response.map(|_| empty());
        }
        headers::strip_hop_by_hop(response.headers_mut());
        response.map(|body| Tied { body, connection }.boxed())
    }

    /// Whether the engine host answers `GET /health`, with any status, within the
    /// health timeout. A listener that accepts and never answers counts as no answer.
    pub async fn answers_health(&self) -> bool {
        match tokio::time::timeout(self.health_timeout, self.probe_health()).await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                debug!(%error, "health probe failed");
                false
            }
            Err(_) => {
                debug!(limit = ?self.health_timeout, "health probe timed out");
                false
            }
        }
    }

    async fn probe_health(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let (mut sender, _connection) = self.connect::<Empty<Bytes>>().await?;
        let request = Request::builder()
            .method(Method::GET)
            .uri("/health")
            .header(HOST, "omlx-server")
            .body(Empty::new())?;
        sender.send_request(request).await?;
        Ok(())
    }

    async fn connect<B>(
        &self,
    ) -> Result<(SendRequest<B>, Connection), Box<dyn std::error::Error + Send + Sync>>
    where
        B: Body + Send + 'static,
        B::Data: Send,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let stream = UnixStream::connect(&self.socket).await?;
        let (sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
        let driver = tokio::spawn(async move {
            // The request future reports a failed exchange; the driver has nothing to add.
            let _ = connection.with_upgrades().await;
        });
        Ok((sender, Connection(driver)))
    }
}

/// Carry bytes both ways until either side ends; then close both. What was read from
/// the ending side is delivered first. There is nobody to report an error to.
async fn tunnel<C, H>(client: C, host: H)
where
    C: AsyncRead + AsyncWrite,
    H: AsyncRead + AsyncWrite,
{
    let (mut client_reader, mut client_writer) = tokio::io::split(client);
    let (mut host_reader, mut host_writer) = tokio::io::split(host);
    tokio::select! {
        _ = tokio::io::copy(&mut host_reader, &mut client_writer) => {
            let _ = client_writer.shutdown().await;
        }
        _ = tokio::io::copy(&mut client_reader, &mut host_writer) => {
            let _ = host_writer.shutdown().await;
        }
    }
}

/// The request target in origin form: an absolute-form target loses its scheme and
/// authority. `None` for a target that has no origin form, such as the authority form
/// of CONNECT or the asterisk form.
pub fn origin_form(uri: &Uri) -> Option<Uri> {
    let target = uri.path_and_query();
    if uri.scheme().is_some() {
        let path = target.and_then(|target| Uri::try_from(target.as_str()).ok());
        return Some(path.unwrap_or_else(|| Uri::from_static("/")));
    }
    target
        .filter(|target| target.as_str().starts_with('/'))
        .and_then(|target| Uri::try_from(target.as_str()).ok())
}

fn empty() -> ProxyBody {
    Empty::new().map_err(|never| match never {}).boxed()
}

/// A JSON error body in the shape FastAPI gives its own errors.
pub fn json_error(status: StatusCode, detail: &'static str) -> Response<ProxyBody> {
    let body = Full::new(Bytes::from(format!("{{\"detail\":\"{detail}\"}}")))
        .map_err(|never| match never {})
        .boxed();
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

fn bad_gateway() -> Response<ProxyBody> {
    json_error(StatusCode::BAD_GATEWAY, "Bad Gateway")
}
