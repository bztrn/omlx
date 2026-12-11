// SPDX-License-Identifier: Apache-2.0
//! The client against hand-written hosts over a Unix socket.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{Method, StatusCode};
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::fake::FakeHost;
use omlx_ewp::server::{KEEPALIVE_FRAME, bind, error_response, event_frame, event_stream_response};
use omlx_ewp::types::{Event, EvictRequest, GenerationRequest, Input, Out, Sampling};
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::oneshot;

struct Served {
    client: EwpClient,
    _dir: TempDir,
}

fn serve(router: Router) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("ewp.sock");
    let listener = bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    Served {
        client: EwpClient::new(path),
        _dir: dir,
    }
}

fn request(id: &str, model: &str, max_tokens: u32) -> GenerationRequest {
    GenerationRequest {
        id: id.to_owned(),
        model: model.to_owned(),
        input: Input::Chat {
            messages: vec![json!({"role": "user", "content": "hello big world"})],
            tools: None,
            chat_template_kwargs: None,
        },
        sampling: Sampling {
            max_tokens: Some(max_tokens),
            ..Sampling::default()
        },
    }
}

fn out(event: &Event) -> &Out {
    match event {
        Event::Out(out) => out,
        other => panic!("expected out, got {other:?}"),
    }
}

#[tokio::test]
async fn keepalives_and_unknown_events_are_skipped() {
    let frames = vec![
        Bytes::from_static(KEEPALIVE_FRAME),
        Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\",\"later\":1}\n\n"),
        Bytes::from_static(b"event: progress\ndata: {\"percent\":50}\n\n"),
        Bytes::from_static(KEEPALIVE_FRAME),
        event_frame(&Event::Out(Out {
            new_text: "hi".to_owned(),
            finished: true,
            finish_reason: Some("stop".to_owned()),
            prompt_tokens: 1,
            completion_tokens: 1,
            cached_tokens: 0,
            tool_calls: None,
            new_token_ids: None,
        }))
        .unwrap(),
    ];
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let frames = frames.clone();
            async move { event_stream_response(stream::iter(frames)) }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    let last = stream.next().await.unwrap().unwrap();
    assert_eq!(out(&last).new_text, "hi");
    assert_eq!(stream.next().await.unwrap(), None);
    assert_eq!(stream.keepalives(), 2);
}

#[tokio::test]
async fn an_event_after_the_terminal_is_a_protocol_error() {
    let frames = vec![
        Bytes::from_static(b"event: error\ndata: {\"code\":\"internal\",\"message\":\"x\"}\n\n"),
        Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\"}\n\n"),
    ];
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let frames = frames.clone();
            async move { event_stream_response(stream::iter(frames)) }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "error");
    match stream.next().await {
        Err(EwpError::Decode(message)) => {
            assert_eq!(message, "event 'queued' after the terminal event");
        }
        other => panic!("expected decode error, got {other:?}"),
    }
}

#[tokio::test]
async fn connect_failure_names_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let client = EwpClient::new(dir.path().join("absent.sock"));
    let error = client.hello().await.unwrap_err();
    assert!(matches!(error, EwpError::Connect { .. }), "{error:?}");
    assert!(error.to_string().contains("absent.sock"));
}

fn queued_frame() -> Bytes {
    Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\"}\n\n")
}

#[tokio::test]
async fn a_stream_that_ends_without_terminal_event_is_a_dead_host() {
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(|| async { event_stream_response(stream::iter(vec![queued_frame()])) }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    assert!(matches!(stream.next().await, Err(EwpError::HostDied)));
}

#[tokio::test]
async fn dropping_the_stream_closes_the_connection() {
    let (closed_tx, closed_rx) = oneshot::channel::<()>();
    let guard = Arc::new(Mutex::new(Some(closed_tx)));
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let sender = guard.lock().unwrap().take();
            async move {
                let frames = stream::iter(vec![queued_frame()])
                    .chain(stream::pending())
                    .map(move |frame| {
                        let _held_until_the_body_is_dropped = &sender;
                        frame
                    });
                event_stream_response(frames)
            }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    drop(stream);
    assert!(closed_rx.await.is_err());
}

#[tokio::test]
async fn error_bodies_become_status_errors() {
    let router = Router::new()
        .route(
            "/_engine/v1/generations",
            post(|| async { error_response(StatusCode::CONFLICT, "duplicate_generation", "busy") }),
        )
        .route(
            "/_engine/v1/hello",
            get(|| async { (StatusCode::BAD_GATEWAY, "upstream down") }),
        );
    let served = serve(router);
    match served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap_err()
    {
        EwpError::Status {
            status,
            code,
            message,
        } => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (409, "duplicate_generation", "busy")
        ),
        other => panic!("expected status error, got {other:?}"),
    }
    let error = served.client.hello().await.unwrap_err();
    assert_eq!(error.to_string(), "http 502: unknown: upstream down");
    let (status, body) = served
        .client
        .raw(Method::GET, "/missing", None)
        .await
        .unwrap();
    assert_eq!((status, body.len()), (StatusCode::NOT_FOUND, 0));
}

const AWKWARD_ID: &str = "a b/c%d é";
const ENCODED_ID: &str = "a%20b%2Fc%25d%20%C3%A9";

#[tokio::test]
async fn ids_in_the_path_are_percent_encoded() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    let router = Router::new().fallback(move |method: Method, uri: http::Uri| {
        recorded
            .lock()
            .unwrap()
            .push(format!("{method} {}", uri.path()));
        async move {
            if method == Method::DELETE {
                StatusCode::NO_CONTENT.into_response()
            } else {
                axum::Json(json!({"id": "m", "evicted": true})).into_response()
            }
        }
    });
    let served = serve(router);
    served
        .client
        .evict(AWKWARD_ID, &EvictRequest::default())
        .await
        .unwrap();
    served.client.delete_generation(AWKWARD_ID).await.unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            format!("POST /_engine/v1/models/{ENCODED_ID}/evict"),
            format!("DELETE /_engine/v1/generations/{ENCODED_ID}"),
        ]
    );
}

#[tokio::test]
async fn the_fake_host_decodes_ids_in_the_path() {
    let served = serve(FakeHost::new().router());
    match served
        .client
        .evict(AWKWARD_ID, &EvictRequest::default())
        .await
        .unwrap_err()
    {
        EwpError::Status {
            status,
            code,
            message,
        } => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (404, "model_not_found", "Model 'a b/c%d é' not found")
        ),
        other => panic!("expected status error, got {other:?}"),
    }
    served.client.delete_generation(AWKWARD_ID).await.unwrap();
}
