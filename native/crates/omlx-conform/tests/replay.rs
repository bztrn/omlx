// SPDX-License-Identifier: Apache-2.0
//! Replaying goldens against a live server over a Unix socket and over TCP.

use std::time::Duration;

use axum::Router;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use omlx_conform::golden::{self, Exchange};
use omlx_conform::masks::Masks;
use omlx_conform::replay::{Target, replay};
use tempfile::TempDir;

const MASKS: &str = r#"{"version": 1, "ignore_response_headers": ["date", "content-length"],
  "mask_response_headers": [], "rules": [{"path": "/echo", "json": ["/id"]}]}"#;

fn app() -> Router {
    Router::new()
        .route("/health", get(|| async { r#"{"status":"ok"}"# }))
        .route(
            "/echo",
            post(|headers: HeaderMap, body: String| async move {
                let host = headers["host"].to_str().unwrap_or_default().to_owned();
                format!(r#"{{"id":"{}","host":"{host}","body":{body}}}"#, body.len())
            }),
        )
}

fn line(
    test: &str,
    seq: u32,
    method: &str,
    target: &str,
    body: &str,
    status: u16,
    answer: &str,
) -> String {
    serde_json::json!({
        "test": test, "seq": seq,
        "request": {"method": method, "target": target,
                    "headers": [["host", "recorded"], ["content-type", "application/json"]], "body": body},
        "response": {"status": status, "headers": [["content-type", "text/plain; charset=utf-8"]], "body": answer}
    })
    .to_string()
}

fn goldens(answer_id: &str) -> Vec<Exchange> {
    let text = [
        line("t::a", 0, "GET", "/health", "", 200, r#"{"status":"ok"}"#),
        line(
            "t::a",
            1,
            "POST",
            "/echo?x=1",
            r#"{"k":1}"#,
            200,
            &format!(r#"{{"id":"{answer_id}","host":"testserver","body":{{"k":1}}}}"#),
        ),
    ]
    .join("\n");
    golden::parse_jsonl(&text, "inline").unwrap()
}

async fn serve_uds() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.sock");
    let listener = omlx_ewp::server::bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, app()).await });
    (dir, path)
}

#[tokio::test]
async fn a_conformant_server_has_no_differences() {
    let (_dir, path) = serve_uds().await;
    let target = Target::new("http://testserver", Some(path)).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let outcomes = replay(&target, &masks, &goldens("99"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.differences.is_empty()),
        "{outcomes:?}"
    );
    assert_eq!(
        outcomes[1].response.payload.body.as_deref(),
        Some(r#"{"id":"7","host":"testserver","body":{"k":1}}"#)
    );
}

#[tokio::test]
async fn differences_become_diff_lines() {
    let (_dir, path) = serve_uds().await;
    let target = Target::new("http://testserver", Some(path)).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let mut exchanges = goldens("7");
    exchanges[0].response.payload.body = Some(r#"{"status":"down"}"#.to_owned());
    let outcomes = replay(&target, &masks, &exchanges, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        outcomes[0].lines(),
        [r#"DIFF t::a #0 GET /health: body /status: golden "down" != actual "ok""#]
    );
    assert_eq!(outcomes[1].lines(), Vec::<String>::new());
}

#[tokio::test]
async fn tcp_targets_use_the_base_url_address() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app()).await });
    let target = Target::new(&format!("http://127.0.0.1:{port}"), None).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let outcomes = replay(&target, &masks, &goldens("7"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        outcomes[1].lines(),
        [format!(
            r#"DIFF t::a #1 POST /echo?x=1: body /host: golden "testserver" != actual "127.0.0.1:{port}""#
        )]
    );
}

#[tokio::test]
async fn unreachable_targets_and_bad_urls_are_errors() {
    assert_eq!(
        Target::new("https://x", None).unwrap_err().to_string(),
        "--base-url must be an http:// URL"
    );
    let dir = tempfile::tempdir().unwrap();
    let target = Target::new("http://testserver", Some(dir.path().join("none.sock"))).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let error = replay(&target, &masks, &goldens("7"), Duration::from_secs(5))
        .await
        .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.starts_with("t::a #0: connect "), "{message}");
    assert!(message.contains("none.sock"), "{message}");
}
