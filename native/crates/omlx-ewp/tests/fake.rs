// SPDX-License-Identifier: Apache-2.0
//! The fake host through the client, over a Unix socket.

use std::path::PathBuf;

use axum::Router;
use http::{Method, StatusCode};
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::fake::{FAKE_EMBED, FAKE_LLM, FAKE_RERANK, FakeHost, Fault};
use omlx_ewp::server::bind;
use omlx_ewp::types::{
    EmbeddingsRequest, Event, EvictRequest, GenerationRequest, Input, Out, PrepareRequest, Queued,
    RerankRequest, Sampling,
};
use serde_json::json;
use tempfile::TempDir;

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

async fn collect(client: &EwpClient, request: &GenerationRequest) -> Vec<Event> {
    let mut stream = client.generate(request).await.unwrap();
    let mut events = Vec::new();
    while let Some(event) = stream.next().await.unwrap() {
        events.push(event);
    }
    events
}

fn out(event: &Event) -> &Out {
    match event {
        Event::Out(out) => out,
        other => panic!("expected out, got {other:?}"),
    }
}

#[tokio::test]
async fn hello_reports_the_fake_host() {
    let served = serve(FakeHost::new().router());
    let hello = served.client.hello().await.unwrap();
    assert_eq!(hello.ewp, 1);
    assert_eq!(hello.host, "fake");
    assert_eq!(hello.pid, std::process::id());
    assert_eq!(
        hello.capabilities,
        [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank"
        ]
    );
}

#[tokio::test]
async fn generation_yields_ordered_events_and_one_terminal() {
    let served = serve(FakeHost::new().router());
    let events = collect(&served.client, &request("g1", FAKE_LLM, 3)).await;
    let names: Vec<&str> = events.iter().map(Event::name).collect();
    assert_eq!(names, ["queued", "loading", "out", "out", "out"]);
    assert_eq!(
        events[0],
        Event::Queued(Queued {
            id: "g1".to_owned(),
            model: FAKE_LLM.to_owned()
        })
    );
    let text: String = events[2..]
        .iter()
        .map(|e| out(e).new_text.as_str())
        .collect();
    assert_eq!(text, "t0 t1 t2");
    let last = out(&events[4]);
    assert_eq!(
        (last.finished, last.finish_reason.as_deref()),
        (true, Some("length"))
    );
    assert_eq!((last.prompt_tokens, last.completion_tokens), (3, 3));
    assert_eq!(last.new_token_ids, Some(vec![2]));
    assert_eq!(out(&events[2]).finish_reason, None);

    let again = collect(&served.client, &request("g2", FAKE_LLM, 1)).await;
    let names: Vec<&str> = again.iter().map(Event::name).collect();
    assert_eq!(names, ["queued", "out"]);
}

#[tokio::test]
async fn unknown_model_ends_with_an_error_event() {
    let served = serve(FakeHost::new().router());
    let events = collect(&served.client, &request("g1", "nope", 3)).await;
    assert_eq!(events.len(), 2);
    match &events[1] {
        Event::Error(error) => {
            assert_eq!(error.code, "model_not_found");
            assert_eq!(error.message, "Model 'nope' cannot generate");
        }
        other => panic!("expected error, got {other:?}"),
    }
}

#[tokio::test]
async fn refusals_before_the_stream_are_status_errors() {
    let served = serve(FakeHost::new().router());
    let bad_id = served
        .client
        .generate(&request("has space", FAKE_LLM, 3))
        .await
        .unwrap_err();
    match bad_id {
        EwpError::Status { status, code, .. } => {
            assert_eq!((status, code.as_str()), (400, "invalid_request"));
        }
        other => panic!("expected status error, got {other:?}"),
    }
    let (status, body) = served
        .client
        .raw(Method::POST, "/generations", Some(b"{not json".to_vec()))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");

    let mut live = served
        .client
        .generate(&request("dup", FAKE_LLM, 1024))
        .await
        .unwrap();
    assert_eq!(live.next().await.unwrap().unwrap().name(), "queued");
    let duplicate = served
        .client
        .generate(&request("dup", FAKE_LLM, 1))
        .await
        .unwrap_err();
    match duplicate {
        EwpError::Status {
            status,
            code,
            message,
        } => {
            assert_eq!((status, code.as_str()), (409, "duplicate_generation"));
            assert_eq!(message, "generation 'dup' is still running");
        }
        other => panic!("expected status error, got {other:?}"),
    }
}

#[tokio::test]
async fn delete_ends_the_stream_with_an_abort_terminal() {
    let served = serve(FakeHost::new().router());
    served
        .client
        .delete_generation("never-started")
        .await
        .unwrap();
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 1024))
        .await
        .unwrap();
    let mut produced = 0;
    let mut terminal = None;
    while let Some(event) = stream.next().await.unwrap() {
        if let Event::Out(out) = event {
            if out.finished {
                terminal = Some(out);
            } else {
                produced += 1;
                if produced == 1 {
                    served.client.delete_generation("g1").await.unwrap();
                    served.client.delete_generation("g1").await.unwrap();
                }
            }
        }
    }
    let terminal = terminal.unwrap();
    assert_eq!(terminal.finish_reason.as_deref(), Some("abort"));
    assert_eq!(terminal.new_text, "");
    assert!(produced < 1024, "abort came after {produced} tokens");
    assert_eq!(terminal.completion_tokens, produced);
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!((row.leases, row.active, row.loaded), (0, 0, true));
}

#[tokio::test]
async fn dropping_the_stream_aborts_the_generation() {
    let host = FakeHost::new();
    let served = serve(host.router());
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 1024))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!(row.active, 1);
    drop(stream);
    host.wait_dropped("g1").await;
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!((row.leases, row.active), (0, 0));
}

#[tokio::test]
async fn a_stream_without_terminal_event_is_a_dead_host() {
    let served = serve(FakeHost::with_fault(Fault::NoTerminal).router());
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 2))
        .await
        .unwrap();
    let mut names = Vec::new();
    let error = loop {
        match stream.next().await {
            Ok(Some(event)) => names.push(event.name()),
            Ok(None) => panic!("stream ended cleanly"),
            Err(error) => break error,
        }
    };
    assert_eq!(names, ["queued", "loading", "out"]);
    assert!(matches!(error, EwpError::HostDied), "{error:?}");
}

#[tokio::test]
async fn unary_routes_round_trip() {
    let served = serve(FakeHost::new().router());
    let prepared = served
        .client
        .prepare(&PrepareRequest {
            model: FAKE_LLM.to_owned(),
            input: request("p", FAKE_LLM, 1).input,
        })
        .await
        .unwrap();
    assert_eq!(prepared.prompt, "hello big world");
    assert_eq!(prepared.prompt_tokens, 3);
    assert_eq!(prepared.token_ids, [0, 1, 2]);

    let memory = served.client.memory().await.unwrap();
    let ids: Vec<&str> = memory.models.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, [FAKE_EMBED, FAKE_LLM, FAKE_RERANK]);
    assert_eq!(memory.resident_bytes, 0);

    collect(&served.client, &request("g1", FAKE_LLM, 1)).await;
    assert_eq!(served.client.memory().await.unwrap().resident_bytes, 1000);
    let evicted = served
        .client
        .evict(FAKE_LLM, &EvictRequest::default())
        .await
        .unwrap();
    assert_eq!((evicted.id.as_str(), evicted.evicted), (FAKE_LLM, true));
    assert_eq!(served.client.memory().await.unwrap().resident_bytes, 0);
    let missing = served
        .client
        .evict("nope", &EvictRequest::default())
        .await
        .unwrap_err();
    assert!(
        matches!(missing, EwpError::Status { status: 404, .. }),
        "{missing:?}"
    );

    let embedded = served
        .client
        .embeddings(&EmbeddingsRequest {
            model: FAKE_EMBED.to_owned(),
            input: vec!["a b".to_owned(), "c".to_owned()],
        })
        .await
        .unwrap();
    assert_eq!(embedded.embeddings, [[3.0, 1.0], [1.0, 1.0]]);
    assert_eq!((embedded.total_tokens, embedded.dimensions), (3, 2));

    let ranked = served
        .client
        .rerank(&RerankRequest {
            model: FAKE_RERANK.to_owned(),
            query: "q".to_owned(),
            documents: vec!["a".to_owned(), "b".to_owned(), "c d".to_owned()],
            top_n: Some(2),
        })
        .await
        .unwrap();
    assert_eq!(ranked.scores, [1.0, 0.5, 1.0 / 3.0]);
    assert_eq!(ranked.indices, [0, 1]);
    assert_eq!(ranked.total_tokens, 4);

    let (status, _) = served
        .client
        .raw(Method::POST, "/config/apply", Some(b"{}".to_vec()))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}
