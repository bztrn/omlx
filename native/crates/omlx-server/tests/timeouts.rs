// SPDX-License-Identifier: Apache-2.0
//! Timeouts of client connections against a stand-in engine host.

mod common;

use std::convert::Infallible;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::routing::get;
use futures_util::stream;
use omlx_server::routes::BUILTIN;
use omlx_server::serve::Timeouts;
use omlx_server::tls;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use common::{PATIENCE, door_with, host, read_answer, read_until};

const SHORT: Duration = Duration::from_millis(200);
const LONG: Duration = Duration::from_secs(600);

fn app() -> Router {
    Router::new()
        .route("/health", get(|| async { "up" }))
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(SHORT * 3).await;
                "late"
            }),
        )
        .route(
            "/stream",
            get(|| async {
                Body::from_stream(stream::unfold(0u8, |step| async move {
                    match step {
                        0 => Some((Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")), 1)),
                        1 => {
                            tokio::time::sleep(SHORT * 3).await;
                            Some((Ok(Bytes::from_static(b"data: two\n\n")), 2))
                        }
                        _ => None,
                    }
                }))
            }),
        )
}

/// Wait for the front door to close `stream`; the bytes read before the end are returned.
async fn closed(stream: &mut TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    tokio::time::timeout(PATIENCE, stream.read_to_end(&mut received))
        .await
        .expect("the front door kept the connection open")
        .unwrap();
    received
}

#[tokio::test]
async fn an_idle_connection_is_closed_after_the_keep_alive_timeout() {
    let host = host(app());
    let timeouts = Timeouts {
        header_read: LONG,
        keep_alive: SHORT,
        tls_handshake: LONG,
    };
    let address = door_with(&host.socket, BUILTIN, None, timeouts).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "up"));
    assert_eq!(closed(&mut stream).await, b"");
}

#[tokio::test]
async fn a_client_that_sends_nothing_is_closed_after_the_header_timeout() {
    let host = host(app());
    let timeouts = Timeouts {
        header_read: SHORT,
        keep_alive: LONG,
        tls_handshake: LONG,
    };
    let address = door_with(&host.socket, BUILTIN, None, timeouts).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    assert_eq!(closed(&mut stream).await, b"");
}

#[tokio::test]
async fn a_tls_client_without_a_hello_is_closed_after_the_handshake_timeout() {
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = (
        directory.path().join("cert.pem"),
        directory.path().join("key.pem"),
    );
    std::fs::write(&certificate, identity.cert.pem()).unwrap();
    std::fs::write(&key, identity.signing_key.serialize_pem()).unwrap();
    let acceptor = tls::acceptor(&certificate, &key).unwrap();

    let host = host(app());
    let timeouts = Timeouts {
        header_read: LONG,
        keep_alive: LONG,
        tls_handshake: SHORT,
    };
    let address = door_with(&host.socket, BUILTIN, Some(acceptor), timeouts).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    assert_eq!(closed(&mut stream).await, b"");
}

#[tokio::test]
async fn a_request_in_flight_is_never_idle() {
    let host = host(app());
    let timeouts = Timeouts {
        header_read: LONG,
        keep_alive: SHORT,
        tls_handshake: LONG,
    };
    let address = door_with(&host.socket, BUILTIN, None, timeouts).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /slow HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "late"));

    stream
        .write_all(b"GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    let mut text = String::new();
    read_until(&mut stream, &mut text, "0\r\n\r\n").await;
    let (_, body) = text.split_once("\r\n\r\n").unwrap();
    assert_eq!(
        body,
        "B\r\ndata: one\n\n\r\nB\r\ndata: two\n\n\r\n0\r\n\r\n"
    );
}
