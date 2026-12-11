// SPDX-License-Identifier: Apache-2.0
//! EWP client over a Unix socket: one connection per call, drop to abort.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;

use crate::sse::{SseItem, SseParser};
use crate::types::{
    EWP_PREFIX, EmbeddingsRequest, EmbeddingsResponse, ErrorBody, Event, EvictRequest,
    EvictResponse, GenerationRequest, Hello, Memory, PrepareRequest, PrepareResponse,
    RerankRequest, RerankResponse,
};

// Every byte but the RFC 3986 unreserved characters is encoded in a path segment.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn segment(id: &str) -> String {
    utf8_percent_encode(id, SEGMENT).to_string()
}

/// Failure of an EWP call.
#[derive(Debug, thiserror::Error)]
pub enum EwpError {
    #[error("connect {path}: {source}")]
    Connect {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("transport: {0}")]
    Transport(#[from] hyper::Error),
    #[error("http {status}: {code}: {message}")]
    Status {
        status: u16,
        code: String,
        message: String,
    },
    #[error("decode: {0}")]
    Decode(String),
    #[error("the stream ended without a terminal event")]
    HostDied,
}

/// The connection task of one exchange; dropping it closes the socket.
#[derive(Debug)]
pub struct Connection(JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Send one HTTP/1.1 request over `io` and return the response head and body.
pub async fn exchange<S>(
    io: S,
    request: Request<Full<Bytes>>,
) -> Result<(Response<Incoming>, Connection), hyper::Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
    let task = tokio::spawn(async move {
        // A failed connection surfaces as an error on the response or its body.
        let _ = connection.await;
    });
    let response = sender.send_request(request).await?;
    Ok((response, Connection(task)))
}

/// Client for one EWP host.
#[derive(Debug, Clone)]
pub struct EwpClient {
    socket: PathBuf,
}

impl EwpClient {
    /// A client for the host listening on `socket`.
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
        }
    }

    /// The socket path this client connects to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    async fn call(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(Response<Incoming>, Connection), EwpError> {
        let stream =
            UnixStream::connect(&self.socket)
                .await
                .map_err(|source| EwpError::Connect {
                    path: self.socket.clone(),
                    source,
                })?;
        let mut builder = Request::builder()
            .method(method)
            .uri(format!("{EWP_PREFIX}{route}"))
            .header(header::HOST, "ewp");
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        let request = builder
            .body(Full::new(Bytes::from(body.unwrap_or_default())))
            .map_err(|error| EwpError::Decode(error.to_string()))?;
        Ok(exchange(stream, request).await?)
    }

    /// Send a request with a raw body and return the status and the whole body.
    pub async fn raw(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(StatusCode, Bytes), EwpError> {
        let (response, _connection) = self.call(method, route, body).await?;
        let status = response.status();
        let body = response.into_body().collect().await?.to_bytes();
        Ok((status, body))
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<T, EwpError> {
        let (status, body) = self.raw(method, route, body).await?;
        if !status.is_success() {
            return Err(status_error(status, &body));
        }
        serde_json::from_slice(&body).map_err(|error| EwpError::Decode(error.to_string()))
    }

    /// `GET /hello`.
    pub async fn hello(&self) -> Result<Hello, EwpError> {
        self.json(Method::GET, "/hello", None).await
    }

    /// `GET /memory`.
    pub async fn memory(&self) -> Result<Memory, EwpError> {
        self.json(Method::GET, "/memory", None).await
    }

    /// `POST /prepare`.
    pub async fn prepare(&self, request: &PrepareRequest) -> Result<PrepareResponse, EwpError> {
        self.json(Method::POST, "/prepare", Some(encode(request)?))
            .await
    }

    /// `POST /models/{id}/evict`.
    pub async fn evict(
        &self,
        model: &str,
        request: &EvictRequest,
    ) -> Result<EvictResponse, EwpError> {
        let route = format!("/models/{}/evict", segment(model));
        self.json(Method::POST, &route, Some(encode(request)?))
            .await
    }

    /// `POST /embeddings`.
    pub async fn embeddings(
        &self,
        request: &EmbeddingsRequest,
    ) -> Result<EmbeddingsResponse, EwpError> {
        self.json(Method::POST, "/embeddings", Some(encode(request)?))
            .await
    }

    /// `POST /rerank`.
    pub async fn rerank(&self, request: &RerankRequest) -> Result<RerankResponse, EwpError> {
        self.json(Method::POST, "/rerank", Some(encode(request)?))
            .await
    }

    /// `DELETE /generations/{id}`.
    pub async fn delete_generation(&self, id: &str) -> Result<(), EwpError> {
        let route = format!("/generations/{}", segment(id));
        let (status, body) = self.raw(Method::DELETE, &route, None).await?;
        if status != StatusCode::NO_CONTENT {
            return Err(status_error(status, &body));
        }
        Ok(())
    }

    /// `POST /generations`. Dropping the returned stream aborts the generation.
    pub async fn generate(
        &self,
        request: &GenerationRequest,
    ) -> Result<GenerationStream, EwpError> {
        let (response, connection) = self
            .call(Method::POST, "/generations", Some(encode(request)?))
            .await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.into_body().collect().await?.to_bytes();
            return Err(status_error(status, &body));
        }
        Ok(GenerationStream {
            body: response.into_body(),
            _connection: connection,
            parser: SseParser::new(),
            ready: VecDeque::new(),
            terminal_seen: false,
            keepalives: 0,
        })
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, EwpError> {
    serde_json::to_vec(value).map_err(|error| EwpError::Decode(error.to_string()))
}

fn status_error(status: StatusCode, body: &[u8]) -> EwpError {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(parsed) => EwpError::Status {
            status: status.as_u16(),
            code: parsed.error.code,
            message: parsed.error.message,
        },
        Err(_) => EwpError::Status {
            status: status.as_u16(),
            code: "unknown".to_owned(),
            message: String::from_utf8_lossy(body).into_owned(),
        },
    }
}

/// The events of one generation, in order.
#[derive(Debug)]
pub struct GenerationStream {
    body: Incoming,
    _connection: Connection,
    parser: SseParser,
    ready: VecDeque<(Event, String)>,
    terminal_seen: bool,
    keepalives: u64,
}

impl GenerationStream {
    /// The next event; `Ok(None)` once the body ended after the terminal event.
    pub async fn next(&mut self) -> Result<Option<Event>, EwpError> {
        Ok(self.next_with_data().await?.map(|(event, _)| event))
    }

    /// The next event with the data text the host sent for it.
    pub async fn next_with_data(&mut self) -> Result<Option<(Event, String)>, EwpError> {
        loop {
            if let Some((event, data)) = self.ready.pop_front() {
                if self.terminal_seen {
                    return Err(EwpError::Decode(format!(
                        "event '{}' after the terminal event",
                        event.name()
                    )));
                }
                self.terminal_seen = event.is_terminal();
                return Ok(Some((event, data)));
            }
            let Some(frame) = self.body.frame().await else {
                return if self.terminal_seen {
                    Ok(None)
                } else {
                    Err(EwpError::HostDied)
                };
            };
            let Ok(data) = frame?.into_data() else {
                continue;
            };
            for item in self.parser.push(&data) {
                match item {
                    SseItem::Comment(_) => self.keepalives += 1,
                    SseItem::Event { event, data } => {
                        let decoded = Event::decode(&event, &data)
                            .map_err(|error| EwpError::Decode(format!("{event}: {error}")))?;
                        self.ready.extend(decoded.map(|decoded| (decoded, data)));
                    }
                }
            }
        }
    }

    /// Number of keep-alive comments seen so far.
    pub fn keepalives(&self) -> u64 {
        self.keepalives
    }
}
