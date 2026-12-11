// SPDX-License-Identifier: Apache-2.0
//! WebSocket tunnelling and TLS termination against a stand-in engine host.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message as HostMessage, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use omlx_server::routes::BUILTIN;
use omlx_server::tls::{self, TlsError};
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::{Error, Message};

use common::{door, host, read_answer};

fn scheme(headers: &HeaderMap) -> String {
    headers["x-omlx-scheme"].to_str().unwrap().to_owned()
}

async fn relay(headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let scheme = scheme(&headers);
    upgrade.on_upgrade(move |mut socket| async move {
        // Reading on after the close frame lets the host finish the closing handshake.
        while let Some(Ok(message)) = socket.recv().await {
            if let HostMessage::Text(text) = message {
                let reply = HostMessage::Text(format!("{scheme}:{text}").into());
                if socket.send(reply).await.is_err() {
                    break;
                }
            }
        }
    })
}

fn app() -> Router {
    Router::new()
        .route("/v1/realtime", get(relay))
        .route(
            "/refused",
            get(|| async { (StatusCode::FORBIDDEN, "no").into_response() }),
        )
        .route(
            "/scheme",
            get(|headers: HeaderMap| async move { scheme(&headers) }),
        )
}

#[tokio::test]
async fn a_websocket_is_tunnelled_both_ways() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let (mut socket, response) =
        tokio_tungstenite::connect_async(format!("ws://{address}/v1/realtime"))
            .await
            .unwrap();
    assert_eq!(response.status(), 101);
    for word in ["first", "second"] {
        socket.send(Message::Text(word.into())).await.unwrap();
        let reply = socket.next().await.unwrap().unwrap();
        assert_eq!(reply, Message::Text(format!("http:{word}").into()));
    }
    socket.close(None).await.unwrap();
    assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
    assert!(socket.next().await.is_none());
}

#[tokio::test]
async fn a_refused_upgrade_is_an_ordinary_answer() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let refused = tokio_tungstenite::connect_async(format!("ws://{address}/refused")).await;
    let Err(Error::Http(response)) = refused else {
        panic!("the upgrade went through");
    };
    assert_eq!(response.status(), 403);
    assert_eq!(response.body().as_deref(), Some(b"no".as_slice()));
}

#[tokio::test]
async fn tls_is_terminated_and_reported_to_the_host() {
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = (
        directory.path().join("cert.pem"),
        directory.path().join("key.pem"),
    );
    std::fs::write(&certificate, identity.cert.pem()).unwrap();
    std::fs::write(&key, identity.signing_key.serialize_pem()).unwrap();

    let host = host(app());
    let acceptor = tls::acceptor(&certificate, &key).unwrap();
    let address = door(&host.socket, BUILTIN, Some(acceptor)).await;

    let mut roots = RootCertStore::empty();
    roots.add(identity.cert.der().clone()).unwrap();
    let client = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(client));
    let stream = TcpStream::connect(address).await.unwrap();
    let mut stream = connector
        .connect(ServerName::try_from("localhost").unwrap(), stream)
        .await
        .unwrap();
    stream
        .write_all(b"GET /scheme HTTP/1.1\r\nhost: localhost\r\n\r\n")
        .await
        .unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "https"));
}

#[tokio::test]
async fn unusable_tls_files_are_named() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing.pem");
    let Err(TlsError::Pem { path, .. }) = tls::acceptor(&missing, &missing) else {
        panic!("a missing certificate was accepted");
    };
    assert_eq!(path, missing.display().to_string());

    let identity = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let other = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let (certificate, key) = (
        directory.path().join("cert.pem"),
        directory.path().join("key.pem"),
    );
    std::fs::write(&certificate, identity.cert.pem()).unwrap();
    std::fs::write(&key, other.signing_key.serialize_pem()).unwrap();
    assert!(matches!(
        tls::acceptor(&certificate, &key),
        Err(TlsError::Identity(_))
    ));
}
