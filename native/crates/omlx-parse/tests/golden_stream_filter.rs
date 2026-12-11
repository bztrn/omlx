// SPDX-License-Identifier: Apache-2.0
mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::read_jsonl;
use common::tools::{Replay, profile};
use omlx_parse::stream_filter::{FilterOptions, ToolCallStreamFilter};
use omlx_parse::tools::{NoExternalParsers, TokenizerProfile};
use serde_json::{Value, json};

fn build(session: &Value, replay: Arc<Replay>) -> ToolCallStreamFilter {
    let tool_names: BTreeSet<String> = session["tool_names"]
        .as_array()
        .expect("tool_names")
        .iter()
        .map(|n| n.as_str().expect("tool name").to_string())
        .collect();
    let options = FilterOptions {
        tool_names,
        consume_dsml_separator: session["consume_dsml_separator"].as_bool().expect("flag"),
        capture_ordered_segments: session["capture_ordered_segments"].as_bool().expect("flag"),
    };
    ToolCallStreamFilter::new(profile(&session["tokenizer"]).as_ref(), options, replay)
}

fn run_op(filter: &mut ToolCallStreamFilter, op: &Value) -> Value {
    match op["op"].as_str().expect("op name") {
        "feed" => json!(filter.feed(op["text"].as_str().expect("feed text"))),
        "finish" => json!(filter.finish()),
        "take_recovery_candidate" => json!(filter.take_recovery_candidate()),
        "recovery_candidate_is_payload" => json!(filter.recovery_candidate_is_payload()),
        "take_completed_envelopes" => json!(filter.take_completed_envelopes()),
        "take_ordered_segments" => Value::Array(
            filter
                .take_ordered_segments()
                .iter()
                .map(|s| json!([s.kind.as_str(), s.text]))
                .collect(),
        ),
        "completed_envelope_overflowed" => json!(filter.completed_envelope_overflowed()),
        "envelope_open" => json!(filter.envelope_open()),
        "call_markup_seen" => json!(filter.call_markup_seen()),
        other => panic!("unknown op {other}"),
    }
}

fn replay_sessions(rel: &str, expected_len: usize) {
    let sessions = read_jsonl(rel);
    assert_eq!(sessions.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (n, session) in sessions.iter().enumerate() {
        let replay = Arc::new(Replay::new(&Value::Null, &session["k2"]));
        let mut filter = build(session, Arc::clone(&replay));
        for (k, op) in session["ops"].as_array().expect("ops").iter().enumerate() {
            replay.restart();
            let got = run_op(&mut filter, op);
            if got != op["out"] {
                failures.push(format!(
                    "{rel}#{n} op {k} {}: expected {} got {got}",
                    op["op"], op["out"]
                ));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} sessions differ:\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
}

#[test]
fn session_goldens() {
    replay_sessions("stream_filter/sessions.jsonl", 305);
}

#[test]
fn chunking_goldens() {
    replay_sessions("stream_filter/chunkings.jsonl", 2079);
}

fn filter(start: &str, end: &str) -> ToolCallStreamFilter {
    let tok = TokenizerProfile {
        tool_call_start: Some(start.to_string()),
        tool_call_end: Some(end.to_string()),
        ..TokenizerProfile::default()
    };
    let options = FilterOptions {
        tool_names: BTreeSet::new(),
        consume_dsml_separator: true,
        capture_ordered_segments: false,
    };
    ToolCallStreamFilter::new(Some(&tok), options, Arc::new(NoExternalParsers))
}

#[test]
fn dsml_marker_split_inside_a_multibyte_char() {
    let mut f = filter(
        "<\u{ff5c}DSML\u{ff5c}tool_calls>",
        "</\u{ff5c}DSML\u{ff5c}tool_calls>",
    );
    let chunks = [
        "\u{7b54}\u{6848}\u{662f}",
        "<\u{ff5c}DS",
        "ML\u{ff5c}tool_calls>",
        "<\u{ff5c}DSML\u{ff5c}invoke name=\"f\">",
        "</\u{ff5c}DSML\u{ff5c}invoke>",
        "</\u{ff5c}DSML\u{ff5c}tool_calls>",
        "\u{5b8c}",
    ];
    let out: Vec<String> = chunks.iter().map(|c| f.feed(c)).collect();
    assert_eq!(
        out,
        ["\u{7b54}\u{6848}\u{662f}", "", "", "", "", "", "\u{5b8c}"]
    );
    assert_eq!(f.finish(), "");
}

#[test]
fn cjk_prose_before_a_partial_marker() {
    let mut f = filter("<tool_call>", "</tool_call>");
    assert_eq!(
        f.feed("\u{4e2d}\u{6587}\u{8bf4}\u{660e}<tool_"),
        "\u{4e2d}\u{6587}\u{8bf4}\u{660e}"
    );
    assert_eq!(
        f.feed("call>{\"name\": \"f\", \"arguments\": {}}</tool_call>\u{540e}"),
        "\u{540e}"
    );
    assert_eq!(f.finish(), "");
}

#[test]
fn long_unterminated_envelope_is_linear() {
    let mut f = filter("<tool_call>", "</tool_call>");
    assert_eq!(f.feed("<tool_call>"), "");
    assert_eq!(f.feed("{\"a\": \""), "");
    let chunk = "x".repeat(64);
    for _ in 0..3999 {
        assert_eq!(f.feed(&chunk), "");
    }
    assert_eq!(f.finish(), "");
    assert!(!f.envelope_open());
}
