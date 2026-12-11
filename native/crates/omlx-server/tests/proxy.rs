// SPDX-License-Identifier: Apache-2.0
//! The reverse proxy against a stand-in engine host.

mod common;

use std::convert::Infallible;
use std::future::pending;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{AppendHeaders, IntoResponse};
use axum::routing::{any, get};
use futures_util::stream;
use omlx_server::proxy::Upstream;
use omlx_server::routes::{BUILTIN, Owner, RouteGroup, RouteRule};
use omlx_server::serve::{self, FrontDoor, Timeouts};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Notify, oneshot};

use common::{PATIENCE, door, door_with, host, read_answer, read_until};

const SHORT: Duration = Duration::from_millis(200);
const LONG: Duration = Duration::from_secs(600);

struct Dropped(Option<oneshot::Sender<()>>);

impl Drop for Dropped {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

async fn teapot() -> impl IntoResponse {
    (
        StatusCode::IM_A_TEAPOT,
        [
            ("x-upstream", "yes"),
            ("connection", "x-private"),
            ("x-private", "1"),
        ],
        AppendHeaders([("set-cookie", "a=1"), ("set-cookie", "b=2")]),
        "short and stout",
    )
}

async fn echo(request: Request) -> String {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    format!(
        "{} {} {:?}\n{}",
        parts.method,
        parts.uri,
        parts.version,
        String::from_utf8_lossy(&body)
    )
}

async fn headers(headers: HeaderMap) -> String {
    let mut lines: Vec<String> = headers
        .iter()
        .map(|(name, value)| format!("{name}: {}\n", value.to_str().unwrap()))
        .collect();
    lines.sort();
    lines.concat()
}

fn app() -> Router {
    Router::new()
        .route("/teapot", get(teapot))
        .route("/echo", any(echo))
        .route("/headers", get(headers))
}

fn paced_app() -> Router {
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

async fn send(address: SocketAddr, request: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

#[tokio::test]
async fn status_headers_and_body_pass_through() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /teapot HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let answer = read_answer(&mut stream).await;
    assert_eq!(answer.status, 418);
    assert_eq!(answer.header("x-upstream"), ["yes"]);
    assert_eq!(answer.header("set-cookie"), ["a=1", "b=2"]);
    assert_eq!(answer.header("content-length"), ["15"]);
    assert_eq!(answer.header("connection"), [] as [&str; 0]);
    assert_eq!(answer.header("x-private"), [] as [&str; 0]);
    assert_eq!(answer.body, "short and stout");
}

#[tokio::test]
async fn method_target_and_body_reach_the_host() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let request =
        "POST /echo?q=a%20b&q=%2F HTTP/1.1\r\nhost: testserver\r\ncontent-length: 5\r\n\r\nhello";
    let answer = read_answer(&mut send(address, request).await).await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, "POST /echo?q=a%20b&q=%2F HTTP/1.1\nhello");

    let chunked = "PUT /echo HTTP/1.1\r\nhost: testserver\r\ntransfer-encoding: chunked\r\n\r\n\
                   3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
    let answer = read_answer(&mut send(address, chunked).await).await;
    assert_eq!(answer.body, "PUT /echo HTTP/1.1\nabcde");

    let old = "GET /echo HTTP/1.0\r\n\r\n";
    let answer = read_answer(&mut send(address, old).await).await;
    assert_eq!(answer.body, "GET /echo HTTP/1.0\n");
}

#[tokio::test]
async fn peer_headers_describe_the_client_connection() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let request = "GET /headers HTTP/1.1\r\nhost: testserver\r\nx-omlx-peer: 10.9.8.7:1\r\n\
                   X-Omlx-Local: 10.9.8.7:2\r\nx-omlx-scheme: https\r\nconnection: x-omlx-peer\r\n\
                   x-forwarded-for: 203.0.113.9\r\n\r\n";
    let mut stream = send(address, request).await;
    let client = stream.local_addr().unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!(
        answer.body,
        format!(
            "host: testserver\nx-forwarded-for: 203.0.113.9\nx-omlx-local: {address}\n\
             x-omlx-peer: {client}\nx-omlx-scheme: http\n"
        )
    );
}

#[tokio::test]
async fn engine_paths_are_not_reachable() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let host = host(Router::new().fallback(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { "reached the host" }
    }));
    let address = door(&host.socket, BUILTIN, None).await;
    for target in [
        "/_engine",
        "/_engine/",
        "/_engine/v1/generate?x=1",
        "/%5Fengine/v1/generate",
        "/_%65ngine/v1/generate",
        "/%5f%65ngine",
    ] {
        let request =
            format!("POST {target} HTTP/1.1\r\nhost: testserver\r\ncontent-length: 0\r\n\r\n");
        let answer = read_answer(&mut send(address, &request).await).await;
        assert_eq!(
            (answer.status, answer.body.as_str()),
            (404, "{\"detail\":\"Not Found\"}"),
            "{target}"
        );
        assert_eq!(answer.header("content-type"), ["application/json"]);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let request = "GET /_engineering HTTP/1.1\r\nhost: testserver\r\n\r\n";
    let answer = read_answer(&mut send(address, request).await).await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (200, "reached the host")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_native_route_is_not_forwarded() {
    static RULES: [RouteRule; 1] = [RouteRule {
        method: Method::GET,
        pattern: "/teapot",
        group: RouteGroup::Health,
        default: Owner::Native,
    }];
    let host = host(app());
    let address = door(&host.socket, &RULES, None).await;
    let answer =
        read_answer(&mut send(address, "GET /teapot HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (501, "{\"detail\":\"Not Implemented\"}")
    );
    let answer =
        read_answer(&mut send(address, "GET /echo HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(answer.status, 200);
}

#[tokio::test]
async fn a_missing_host_is_a_bad_gateway() {
    let directory = tempfile::tempdir().unwrap();
    let address = door(&directory.path().join("absent.sock"), BUILTIN, None).await;
    let answer =
        read_answer(&mut send(address, "GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (502, "{\"detail\":\"Bad Gateway\"}")
    );
}

#[tokio::test]
async fn a_stream_arrives_chunk_by_chunk() {
    let release = Arc::new(Notify::new());
    let gate = release.clone();
    let host = host(Router::new().route(
        "/stream",
        get(move || async move {
            Body::from_stream(stream::unfold(0u8, move |step| {
                let gate = gate.clone();
                async move {
                    match step {
                        0 => Some((Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")), 1)),
                        1 => {
                            gate.notified().await;
                            Some((Ok(Bytes::from_static(b"data: two\n\n")), 2))
                        }
                        _ => None,
                    }
                }
            }))
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let mut text = String::new();
    read_until(&mut stream, &mut text, "data: one\n\n").await;
    assert!(!text.contains("data: two"), "{text:?}");
    release.notify_one();
    read_until(&mut stream, &mut text, "0\r\n\r\n").await;
    assert!(text.contains("data: two\n\n"), "{text:?}");
}

#[tokio::test]
async fn closing_the_client_mid_stream_closes_the_host_connection() {
    let (sender, dropped) = oneshot::channel();
    let slot = Arc::new(Mutex::new(Some(sender)));
    let host = host(Router::new().route(
        "/stream",
        get(move || async move {
            let guard = Dropped(slot.lock().unwrap().take());
            Body::from_stream(stream::unfold((0u8, guard), |(step, guard)| async move {
                if step == 1 {
                    pending::<()>().await;
                }
                Some((
                    Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")),
                    (1, guard),
                ))
            }))
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let mut text = String::new();
    read_until(&mut stream, &mut text, "data: one\n\n").await;
    drop(stream);
    tokio::time::timeout(PATIENCE, dropped)
        .await
        .expect("the host never saw the disconnect")
        .unwrap();
}

#[tokio::test]
async fn closing_the_client_before_the_answer_closes_the_host_connection() {
    let (sender, dropped) = oneshot::channel();
    let slot = Arc::new(Mutex::new(Some(sender)));
    let entered = Arc::new(Notify::new());
    let reached = entered.clone();
    let host = host(Router::new().route(
        "/slow",
        get(move || async move {
            let _guard = Dropped(slot.lock().unwrap().take());
            reached.notify_one();
            pending::<()>().await
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let stream = send(address, "GET /slow HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    tokio::time::timeout(PATIENCE, entered.notified())
        .await
        .expect("the request never reached the host");
    drop(stream);
    tokio::time::timeout(PATIENCE, dropped)
        .await
        .expect("the host never saw the disconnect")
        .unwrap();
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
    let host = host(paced_app());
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
    let host = host(paced_app());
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
async fn a_request_in_flight_is_never_idle() {
    let host = host(paced_app());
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

#[tokio::test]
async fn a_health_probe_gives_up_on_a_silent_socket() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let silent = tokio::net::UnixListener::bind(&socket).unwrap();
    let upstream = Upstream::new(&socket).with_health_timeout(Duration::from_millis(100));
    let probe = tokio::spawn(async move { upstream.answers_health().await });
    let (_held, _) = silent.accept().await.unwrap();
    let answered = tokio::time::timeout(PATIENCE, probe)
        .await
        .expect("the probe waited on the silent socket")
        .unwrap();
    assert!(!answered);
}

#[tokio::test]
async fn a_target_not_in_origin_form_is_refused_without_forwarding() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let host = host(Router::new().fallback(move |request: Request| {
        counter.fetch_add(1, Ordering::SeqCst);
        echo(request)
    }));
    let address = door(&host.socket, BUILTIN, None).await;
    for request in [
        "CONNECT evil.test:443 HTTP/1.1\r\nhost: evil.test:443\r\n\r\n",
        "OPTIONS * HTTP/1.1\r\nhost: testserver\r\n\r\n",
    ] {
        let answer = read_answer(&mut send(address, request).await).await;
        assert_eq!(
            (answer.status, answer.body.as_str()),
            (400, "{\"detail\":\"Bad Request\"}"),
            "{request}"
        );
        assert_eq!(answer.header("content-type"), ["application/json"]);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let absolute = "GET http://example.test/echo?q=1 HTTP/1.1\r\nhost: example.test\r\n\r\n";
    let answer = read_answer(&mut send(address, absolute).await).await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (200, "GET /echo?q=1 HTTP/1.1\n")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn peer_headers_on_a_dual_stack_listener_match_the_python_server() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("skipped: this machine has no IPv6 loopback");
        return;
    }
    let host = host(app());
    let listener = serve::bind("[::]:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let front = Arc::new(FrontDoor::new(Upstream::new(&host.socket), BUILTIN));
    tokio::spawn(serve::accept(listener, None, front));
    // uvicorn on [::] reports these hosts for the client and the server of the
    // connection: getnameinfo text of the accepted socket's addresses.
    for (target, text) in [("127.0.0.1", "::ffff:127.0.0.1"), ("[::1]", "::1")] {
        let mut stream = send(
            format!("{target}:{port}").parse().unwrap(),
            "GET /headers HTTP/1.1\r\nhost: testserver\r\n\r\n",
        )
        .await;
        let client = stream.local_addr().unwrap().port();
        let answer = read_answer(&mut stream).await;
        let lines: Vec<&str> = answer
            .body
            .lines()
            .filter(|line| line.starts_with("x-omlx-local") || line.starts_with("x-omlx-peer"))
            .collect();
        assert_eq!(
            lines,
            [
                format!("x-omlx-local: [{text}]:{port}"),
                format!("x-omlx-peer: [{text}]:{client}"),
            ],
            "{target}"
        );
    }
}
