// SPDX-License-Identifier: Apache-2.0
// Each test binary uses its own part of this module.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use omlx_server::proxy::Upstream;
use omlx_server::routes::RouteRule;
use omlx_server::serve::{self, FrontDoor, Timeouts};
use tempfile::TempDir;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::UnixListener;
use tokio_rustls::TlsAcceptor;

pub const PATIENCE: Duration = Duration::from_secs(20);

/// An engine host stand-in: `app` served over HTTP/1.1 on a Unix socket.
pub struct Host {
    pub socket: PathBuf,
    _directory: TempDir,
}

pub fn host(app: Router) -> Host {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    serve_on(&socket, app);
    Host {
        socket,
        _directory: directory,
    }
}

pub fn serve_on(socket: &Path, app: Router) {
    let listener = UnixListener::bind(socket).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
}

/// Start a front door for `socket` on a free loopback port.
pub async fn door(
    socket: &Path,
    rules: &'static [RouteRule],
    tls: Option<TlsAcceptor>,
) -> SocketAddr {
    door_with(socket, rules, tls, Timeouts::default()).await
}

/// Start a front door for `socket` on a free loopback port with the given timeouts.
pub async fn door_with(
    socket: &Path,
    rules: &'static [RouteRule],
    tls: Option<TlsAcceptor>,
    timeouts: Timeouts,
) -> SocketAddr {
    let listener = serve::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let door = Arc::new(FrontDoor::new(Upstream::new(socket), rules).with_timeouts(timeouts));
    tokio::spawn(serve::accept(listener, tls, door));
    address
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }
}

/// Read bytes until `text` holds `marker`; the result is everything read so far.
pub async fn read_until<S: AsyncRead + Unpin>(stream: &mut S, text: &mut String, marker: &str) {
    let mut chunk = [0u8; 1024];
    while !text.contains(marker) {
        let count = tokio::time::timeout(PATIENCE, stream.read(&mut chunk))
            .await
            .expect("the peer went silent")
            .unwrap();
        assert_ne!(count, 0, "stream ended before {marker:?}; got {text:?}");
        text.push_str(std::str::from_utf8(&chunk[..count]).unwrap());
    }
}

/// Read one response that carries a `content-length`.
pub async fn read_answer<S: AsyncRead + Unpin>(stream: &mut S) -> Answer {
    let mut text = String::new();
    read_until(stream, &mut text, "\r\n\r\n").await;
    let (head, rest) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .map(|line| line.split_once(": ").unwrap())
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .map_or(0, |(_, value)| value.parse().unwrap());
    let mut body = rest.as_bytes().to_vec();
    while body.len() < length {
        let mut chunk = [0u8; 1024];
        let count = tokio::time::timeout(PATIENCE, stream.read(&mut chunk))
            .await
            .expect("the peer went silent")
            .unwrap();
        assert_ne!(count, 0, "stream ended inside the body");
        body.extend_from_slice(&chunk[..count]);
    }
    Answer {
        status,
        headers,
        body: String::from_utf8(body).unwrap(),
    }
}
