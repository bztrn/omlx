// SPDX-License-Identifier: Apache-2.0
//! Masks files: parsing, path selection, pointer patterns and header rules.

use omlx_conform::masks::{HeaderRule, MASKED, Masks, Pattern};
use serde_json::{Value, json};

const MASKS: &str = r#"{
  "version": 1,
  "ignore_response_headers": ["Date"],
  "mask_response_headers": ["x-omlx-request-id"],
  "rules": [
    {"path": "/v1/chat/completions", "json": ["/id", "/choices/*/message/tool_calls/*/id"],
     "delta": ["/choices/*/delta/content"]},
    {"path": "/v1/responses(/.*)?", "json": ["/id"]}
  ]
}"#;

fn visited(pattern: &str, mut value: Value) -> Vec<String> {
    let mut seen = Vec::new();
    Pattern::parse(pattern)
        .unwrap()
        .visit(&mut value, &mut |pointer, _| seen.push(pointer.to_owned()));
    seen
}

#[test]
fn star_segments_match_every_member_and_item() {
    let value = json!({"a": [{"b": 1}, {"c": 2}, {"b": 3}], "a/x": {"b": 4}});
    assert_eq!(visited("/a/*/b", value.clone()), ["/a/0/b", "/a/2/b"]);
    assert_eq!(visited("/a/1", value.clone()), ["/a/1"]);
    assert_eq!(visited("/a~1x/b", value.clone()), ["/a/x/b"]);
    assert_eq!(visited("", value.clone()), [""]);
    assert_eq!(visited("/missing/*", value), Vec::<String>::new());
    assert_eq!(
        Pattern::parse("a/b").unwrap_err().to_string(),
        "pointer pattern 'a/b' must start with '/'"
    );
}

#[test]
fn rules_select_by_whole_path_and_mask_present_fields() {
    let masks = Masks::parse(MASKS).unwrap();
    let mut body = json!({
        "id": "chatcmpl-1",
        "choices": [{"message": {"content": "x", "tool_calls": [{"id": "call_1", "type": "function"}]}}]
    });
    masks.select("/v1/chat/completions").mask(&mut body);
    assert_eq!(
        body,
        json!({
            "id": MASKED,
            "choices": [{"message": {"content": "x", "tool_calls": [{"id": MASKED, "type": "function"}]}}]
        })
    );
    let mut untouched = json!({"id": "x"});
    masks
        .select("/v1/chat/completions/extra")
        .mask(&mut untouched);
    masks.select("/v1/chat").mask(&mut untouched);
    assert_eq!(untouched, json!({"id": "x"}));
    let mut nested = json!({"id": "resp_1"});
    masks.select("/v1/responses/resp_1").mask(&mut nested);
    assert_eq!(nested, json!({"id": MASKED}));
}

#[test]
fn deltas_are_taken_out_in_pointer_order() {
    let masks = Masks::parse(MASKS).unwrap();
    let mut chunk = json!({"choices": [
        {"index": 0, "delta": {"content": "Hi"}},
        {"index": 1, "delta": {"content": "Yo", "role": "assistant"}},
        {"index": 2, "delta": {"content": null}}
    ]});
    let deltas = masks.select("/v1/chat/completions").take_deltas(&mut chunk);
    assert_eq!(
        deltas,
        [
            ("/choices/0/delta/content".to_owned(), "Hi".to_owned()),
            ("/choices/1/delta/content".to_owned(), "Yo".to_owned()),
        ]
    );
    assert_eq!(
        chunk["choices"][1]["delta"],
        json!({"content": "", "role": "assistant"})
    );
    assert_eq!(chunk["choices"][2]["delta"], json!({"content": null}));
}

#[test]
fn header_names_are_case_insensitive() {
    let masks = Masks::parse(MASKS).unwrap();
    assert_eq!(masks.header_rule("date"), HeaderRule::Ignore);
    assert_eq!(masks.header_rule("x-omlx-request-id"), HeaderRule::Mask);
    assert_eq!(masks.header_rule("content-type"), HeaderRule::Compare);
}

#[test]
fn malformed_masks_files_are_refused() {
    let version = MASKS.replace("\"version\": 1", "\"version\": 2");
    assert_eq!(
        Masks::parse(&version).unwrap_err().to_string(),
        "unsupported masks version 2"
    );
    let unknown = MASKS.replace("\"rules\"", "\"rulez\"");
    assert!(Masks::parse(&unknown).is_err());
    let regex = MASKS.replace("/v1/responses(/.*)?", "/v1/(");
    assert_eq!(
        Masks::parse(&regex).unwrap_err().to_string(),
        "rule path '/v1/('"
    );
}
