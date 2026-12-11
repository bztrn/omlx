// SPDX-License-Identifier: Apache-2.0
//! Helpers for writing an EWP host with axum.

use std::convert::Infallible;
use std::path::Path;

use axum::Json;
use axum::body::Body;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use http::{StatusCode, header};
use tokio::net::UnixListener;

use crate::types::{ErrorBody, ErrorInfo, Event};

/// The comment a host sends when a generation stream has been silent.
pub const KEEPALIVE_FRAME: &[u8] = b": ka\n\n";

/// Encode one event as an SSE frame.
pub fn event_frame(event: &Event) -> Result<Bytes, serde_json::Error> {
    let data = event.data()?;
    Ok(Bytes::from(format!(
        "event: {}\ndata: {data}\n\n",
        event.name()
    )))
}

/// A JSON error answer with the EWP error body.
pub fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    let body = ErrorBody {
        error: ErrorInfo {
            code: code.to_owned(),
            message: message.to_owned(),
        },
    };
    (status, Json(body)).into_response()
}

/// A `text/event-stream` answer made of already encoded frames.
pub fn event_stream_response<S>(frames: S) -> Response
where
    S: Stream<Item = Bytes> + Send + 'static,
{
    let body = Body::from_stream(frames.map(Ok::<Bytes, Infallible>));
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// Bind a Unix socket at `path`, replacing a socket file left by an earlier run.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    UnixListener::bind(path)
}
