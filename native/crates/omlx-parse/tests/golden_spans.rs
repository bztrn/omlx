// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records};
use omlx_parse::tools::spans::{
    MAX_BOUNDARY_SCAN, json_value_end, json_value_end_bytes, marker_payloads,
    repair_parameter_open_tags, strip_marker_spans, wrap_naked_function_calls,
};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn index(rec: &Value) -> usize {
    usize::try_from(arg(rec, "start").as_i64().expect("start is an int")).expect("start >= 0")
}

#[test]
fn json_value_end_goldens() {
    check_records("tool_calls/_json_value_end.jsonl", 20, |rec| {
        Ok(json!(json_value_end(arg_str(rec, "text"), index(rec))))
    });
}

#[test]
fn marker_payloads_goldens() {
    check_records("tool_calls/_marker_payloads.jsonl", 5, |rec| {
        Ok(json!(marker_payloads(
            arg_str(rec, "text"),
            arg_str(rec, "start_marker"),
            arg_str(rec, "end_marker")
        )))
    });
}

#[test]
fn strip_marker_spans_goldens() {
    check_records("tool_calls/_strip_marker_spans.jsonl", 3, |rec| {
        Ok(json!(strip_marker_spans(
            arg_str(rec, "text"),
            arg_str(rec, "start_marker"),
            arg_str(rec, "end_marker")
        )))
    });
}

#[test]
fn wrap_naked_function_calls_goldens() {
    check_records("tool_calls/_wrap_naked_function_calls.jsonl", 5, |rec| {
        Ok(json!(wrap_naked_function_calls(arg_str(rec, "text"))))
    });
}

#[test]
fn repair_parameter_open_tags_goldens() {
    check_records("tool_calls/repair_parameter_open_tags.jsonl", 3, |rec| {
        Ok(json!(repair_parameter_open_tags(arg_str(rec, "text"))))
    });
}

#[test]
fn json_value_end_counts_chars_not_bytes() {
    let text = "\u{6570}\u{636e} {\"\u{540d}\": \"\u{503c}\"} \u{5c3e}";
    assert_eq!(json_value_end(text, 2), Some(13));
    assert_eq!(json_value_end(text, 3), Some(13));
    let start = text.char_indices().nth(2).map(|(i, _)| i).unwrap();
    let end = json_value_end_bytes(text, start).unwrap();
    assert_eq!(&text[start..end], " {\"\u{540d}\": \"\u{503c}\"}");
}

#[test]
fn json_value_end_bound_is_262144_chars() {
    assert_eq!(MAX_BOUNDARY_SCAN, 262_144);
    let fits = format!("{{\"a\": \"{}\"}}", "x".repeat(MAX_BOUNDARY_SCAN - 9));
    assert_eq!(fits.len(), MAX_BOUNDARY_SCAN);
    assert_eq!(json_value_end(&fits, 0), Some(MAX_BOUNDARY_SCAN));
    assert_eq!(
        json_value_end(&format!(" {fits}"), 0),
        Some(MAX_BOUNDARY_SCAN + 1)
    );
    assert_eq!(json_value_end(&format!("{fits} "), 0), None);
    let wide = format!("{{\"a\": \"{}\"}}", "\u{e9}".repeat(MAX_BOUNDARY_SCAN - 9));
    assert_eq!(json_value_end(&wide, 0), Some(MAX_BOUNDARY_SCAN));
    let deep = "[".repeat(100_000);
    assert_eq!(json_value_end(&deep, 0), None);
}

#[test]
fn marker_payloads_bound_counts_chars_after_earlier_envelopes() {
    let text = |k: usize| {
        format!(
            "{}<tool_call>{{\"a\": \"</tool_call>{}\"}}</tool_call>",
            "<tool_call>{}</tool_call>".repeat(3),
            "\u{e9}".repeat(k)
        )
    };
    let fits = marker_payloads(&text(MAX_BOUNDARY_SCAN - 33), "<tool_call>", "</tool_call>");
    let lens: Vec<usize> = fits.iter().map(|p| p.chars().count()).collect();
    assert_eq!(lens, [2, 2, 2, 262_132]);
    let over = marker_payloads(&text(MAX_BOUNDARY_SCAN - 32), "<tool_call>", "</tool_call>");
    assert_eq!(over, ["{}", "{}", "{}", "{\"a\": \""]);
}

#[test]
fn many_envelopes_before_a_long_tail_are_linear() {
    let text = format!(
        "{}{}",
        "<tool_call>{}</tool_call>".repeat(40_000),
        "x".repeat(1_000_000)
    );
    let started = Instant::now();
    let payloads = marker_payloads(&text, "<tool_call>", "</tool_call>");
    let elapsed = started.elapsed();
    assert_eq!(payloads.len(), 40_000);
    assert!(payloads.iter().all(|p| p == "{}"));
    assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
}
