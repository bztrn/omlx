// SPDX-License-Identifier: Apache-2.0
//! The EWP suite passes on the fake host and catches a host that breaks the protocol.

use omlx_conform::ewp_suite::{self, SuiteOptions, Verdict};
use omlx_ewp::client::EwpClient;
use omlx_ewp::fake::{FAKE_EMBED, FAKE_LLM, FAKE_RERANK, FakeHost, Fault};
use tempfile::TempDir;

fn serve(host: FakeHost) -> (TempDir, EwpClient) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ewp.sock");
    let listener = omlx_ewp::server::bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, host.router()).await });
    (dir, EwpClient::new(path))
}

fn options(embedding: bool) -> SuiteOptions {
    SuiteOptions {
        model: FAKE_LLM.to_owned(),
        embedding_model: embedding.then(|| FAKE_EMBED.to_owned()),
        rerank_model: embedding.then(|| FAKE_RERANK.to_owned()),
    }
}

#[tokio::test]
async fn every_check_passes_on_the_fake_host() {
    let (_dir, client) = serve(FakeHost::new());
    let results = ewp_suite::run(&client, &options(true)).await;
    let lines: Vec<String> = results.iter().map(|result| result.line()).collect();
    assert_eq!(
        lines,
        [
            "ok hello",
            "ok memory_shape",
            "ok generation_greedy",
            "ok generation_deterministic",
            "ok completion_input",
            "ok unknown_model",
            "ok invalid_request",
            "ok duplicate_id",
            "ok delete_aborts",
            "ok drop_aborts",
            "ok prepare",
            "ok evict",
            "ok embeddings",
            "ok rerank",
        ]
    );
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 14 passed, 0 skipped, 0 failed"
    );
}

#[tokio::test]
async fn optional_models_are_skipped() {
    let (_dir, client) = serve(FakeHost::new());
    let results = ewp_suite::run(&client, &options(false)).await;
    assert_eq!(
        results[12].verdict,
        Verdict::Skip("no --embedding-model".to_owned())
    );
    assert_eq!(results[13].line(), "skip rerank: no --rerank-model");
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 12 passed, 2 skipped, 0 failed"
    );
}

#[tokio::test]
async fn a_host_that_drops_the_terminal_event_fails() {
    let (_dir, client) = serve(FakeHost::with_fault(Fault::NoTerminal));
    let results = ewp_suite::run(&client, &options(false)).await;
    let failed: Vec<String> = results
        .iter()
        .filter(|result| matches!(result.verdict, Verdict::Fail(_)))
        .map(|result| result.line())
        .collect();
    assert_eq!(
        failed,
        [
            "FAIL generation_greedy: the stream ended without a terminal event",
            "FAIL generation_deterministic: the stream ended without a terminal event",
            "FAIL completion_input: the stream ended without a terminal event",
            "FAIL drop_aborts: the stream ended without a terminal event",
            "FAIL prepare: the stream ended without a terminal event",
            "FAIL evict: the stream ended without a terminal event",
        ]
    );
}

#[tokio::test]
async fn an_absent_host_fails_every_check_that_needs_it() {
    let dir = tempfile::tempdir().unwrap();
    let client = EwpClient::new(dir.path().join("none.sock"));
    let results = ewp_suite::run(&client, &options(false)).await;
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 0 passed, 2 skipped, 12 failed"
    );
    assert!(results[0].line().starts_with("FAIL hello: connect "));
}

#[tokio::test]
async fn a_host_that_keeps_generating_after_a_drop_fails() {
    let (_dir, client) = serve(FakeHost::with_fault(Fault::IgnoreDisconnect));
    let results = ewp_suite::run(&client, &options(false)).await;
    let failed: Vec<String> = results
        .iter()
        .filter(|result| matches!(result.verdict, Verdict::Fail(_)))
        .map(|result| result.line())
        .collect();
    let busy = "ModelRow { id: \"fake-llm\", loaded: true, loading: false, pinned: false, \
                estimated_bytes: 1000, resident_bytes: 1000, leases: 1, active: 1 }";
    assert_eq!(
        failed,
        [
            format!("FAIL drop_aborts: idle after drop not reached within 10s: {busy}"),
            format!("FAIL evict: idle before evict not reached within 10s: {busy}"),
        ]
    );
}

#[tokio::test]
async fn a_host_whose_events_break_the_schema_fails() {
    let (_dir, client) = serve(FakeHost::with_fault(Fault::NullTokenIds));
    let results = ewp_suite::run(&client, &options(false)).await;
    let failed: Vec<String> = results
        .iter()
        .filter(|result| matches!(result.verdict, Verdict::Fail(_)))
        .map(|result| result.line())
        .collect();
    let schema = "Out schema: /new_token_ids: null is not of type \"array\"";
    assert_eq!(
        failed,
        [
            format!("FAIL generation_greedy: {schema}"),
            format!("FAIL generation_deterministic: {schema}"),
            format!("FAIL completion_input: {schema}"),
            format!("FAIL drop_aborts: {schema}"),
            format!("FAIL prepare: {schema}"),
            format!("FAIL evict: {schema}"),
        ]
    );
}

#[tokio::test]
async fn a_model_that_stops_before_the_calibration_ends_skips_the_drop_check() {
    let (_dir, client) = serve(FakeHost::with_fault(Fault::StopEarly));
    let results = ewp_suite::run(&client, &options(false)).await;
    let lines: Vec<String> = results.iter().map(|result| result.line()).collect();
    assert_eq!(
        lines,
        [
            "ok hello",
            "ok memory_shape",
            "ok generation_greedy",
            "ok generation_deterministic",
            "ok completion_input",
            "ok unknown_model",
            "ok invalid_request",
            "ok duplicate_id",
            "ok delete_aborts",
            "skip drop_aborts: the calibration ended with finish_reason Some(\"stop\") \
             after 48 of 64 tokens",
            "ok prepare",
            "ok evict",
            "skip embeddings: no --embedding-model",
            "skip rerank: no --rerank-model",
        ]
    );
}
