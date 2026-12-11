// SPDX-License-Identifier: Apache-2.0
//! The comparator: exact unary bodies after masking, meaning-level streams.

use omlx_conform::compare::compare;
use omlx_conform::golden::{Payload, RecordedResponse};
use omlx_conform::masks::Masks;

const MASKS: &str = r#"{
  "version": 1,
  "ignore_response_headers": ["date"],
  "mask_response_headers": ["content-length", "x-omlx-request-id"],
  "rules": [
    {"path": "/v1/chat/completions", "json": ["/id", "/created"],
     "delta": ["/choices/*/delta/content"]}
  ]
}"#;
const CHAT: &str = "/v1/chat/completions";

fn response(
    status: u16,
    content_type: &str,
    extra: &[(&str, &str)],
    body: &str,
) -> RecordedResponse {
    let mut headers = vec![("content-type".to_owned(), content_type.to_owned())];
    headers.extend(
        extra
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned())),
    );
    RecordedResponse {
        status,
        headers,
        payload: Payload::from_bytes(body.as_bytes()),
        complete: true,
    }
}

fn json(body: &str) -> RecordedResponse {
    response(200, "application/json", &[], body)
}

fn sse(body: &str) -> RecordedResponse {
    response(200, "text/event-stream; charset=utf-8", &[], body)
}

fn diff(path: &str, golden: &RecordedResponse, actual: &RecordedResponse) -> Vec<String> {
    let masks = Masks::parse(MASKS).unwrap();
    compare(
        &masks,
        path,
        golden,
        &golden.payload.to_bytes().unwrap(),
        actual,
        &actual.payload.to_bytes().unwrap(),
    )
}

fn chunk(id: &str, content: &str) -> String {
    format!(
        "data: {{\"id\":\"{id}\",\"created\":1,\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{content}\"}}}}]}}\n\n"
    )
}

#[test]
fn masked_fields_and_headers_do_not_count() {
    let golden = response(
        200,
        "application/json",
        &[
            ("date", "a"),
            ("content-length", "30"),
            ("x-omlx-request-id", "1"),
        ],
        r#"{"id":"chatcmpl-1","created":5,"model":"m"}"#,
    );
    let actual = response(
        200,
        "application/json",
        &[("content-length", "31"), ("x-omlx-request-id", "2")],
        r#"{"id":"chatcmpl-22","created":6,"model":"m"}"#,
    );
    assert_eq!(diff(CHAT, &golden, &actual), Vec::<String>::new());
}

#[test]
fn unary_differences_name_the_field() {
    let golden = json(r#"{"id":"a","usage":{"total_tokens":3},"choices":[1,2]}"#);
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":4},"choices":[1,2]}"#)
        ),
        ["body /usage/total_tokens: golden 3 != actual 4"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1]}"#)
        ),
        ["body /choices: golden has 2 items, actual has 1"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"usage":{"total_tokens":3},"id":"b","choices":[1,2]}"#)
        ),
        ["body key order differs"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1,2],"x":0}"#)
        ),
        ["body /x: missing in golden"]
    );
    assert_eq!(
        diff(
            "/other",
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1,2]}"#)
        ),
        [r#"body /id: golden "a" != actual "b""#]
    );
}

#[test]
fn status_headers_and_raw_bodies_are_compared() {
    let golden = response(
        503,
        "text/plain",
        &[("retry-after", "5"), ("content-length", "4")],
        "busy",
    );
    let actual = response(200, "text/plain", &[("retry-after", "6")], "idle");
    assert_eq!(
        diff("/x", &golden, &actual),
        [
            "status: golden 503 != actual 200",
            r#"header content-length: golden Some(["4"]) != actual None"#,
            r#"header retry-after: golden Some(["5"]) != actual Some(["6"])"#,
            r#"body: golden "busy" != actual "idle""#,
        ]
    );
}

#[test]
fn an_incomplete_golden_compares_only_the_head() {
    let mut golden = sse(&chunk("a", "Hel"));
    golden.complete = false;
    let actual = sse(&format!("{}{}", chunk("b", "Hello"), chunk("b", " world")));
    assert_eq!(diff(CHAT, &golden, &actual), Vec::<String>::new());
}

#[test]
fn streams_compare_concatenated_text_not_chunking() {
    let golden = sse(&format!(
        "{}{}{}data: [DONE]\n\n",
        chunk("a", "Hi"),
        chunk("a", " the"),
        chunk("a", "re")
    ));
    let rechunked = sse(&format!(
        "{}{}data: [DONE]\n\n",
        chunk("b", "Hi th"),
        chunk("b", "ere")
    ));
    assert_eq!(diff(CHAT, &golden, &rechunked), Vec::<String>::new());
    let changed = sse(&format!("{}data: [DONE]\n\n", chunk("b", "Ho there")));
    assert_eq!(
        diff(CHAT, &golden, &changed),
        [
            r#"stream event 0 (message): text at /choices/0/delta/content golden "Hi there" != actual "Ho there""#
        ]
    );
    let truncated = sse(&chunk("b", "Hi there"));
    assert_eq!(
        diff(CHAT, &golden, &truncated),
        ["stream: golden has 2 events, actual has 1"]
    );
}

#[test]
fn structural_stream_events_must_match() {
    let golden = sse(&format!(
        "{}data: {{\"id\":\"a\",\"created\":1,\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
        chunk("a", "x")
    ));
    let actual = sse(&format!(
        "{}data: {{\"id\":\"b\",\"created\":2,\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"length\"}}]}}\n\n",
        chunk("b", "x")
    ));
    assert_eq!(
        diff(CHAT, &golden, &actual),
        [r#"stream event 1 (message): /choices/0/finish_reason: golden "stop" != actual "length""#]
    );
    let named = sse("event: ping\ndata: {}\n\n");
    let renamed = sse("event: pong\ndata: {}\n\n");
    assert_eq!(
        diff(CHAT, &named, &renamed),
        ["stream event 0 (ping): event name golden ping != actual pong"]
    );
}

#[test]
fn a_stream_event_without_the_golden_delta_is_a_difference() {
    let golden = sse(concat!(
        "data: {\"id\":\"a\",\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: [DONE]\n\n"
    ));
    let actual = sse(concat!(
        "data: {\"id\":\"b\",\"choices\":[{\"delta\":{\"role\":\"assistant\"},\"finish_reason\":\"error\"}]}\n\n",
        "data: [DONE]\n\n"
    ));
    assert_eq!(
        diff(CHAT, &golden, &actual),
        [
            "stream event 0 (message): text at /choices/0/delta/content: missing in actual",
            "stream event 0 (message): /choices/0/delta/content: missing in actual",
        ]
    );
    assert_eq!(
        diff(CHAT, &actual, &golden),
        [
            "stream event 0 (message): text at /choices/0/delta/content: missing in golden",
            "stream event 0 (message): /choices/0/delta/role: missing in actual",
        ]
    );
}

#[test]
fn an_extra_delta_in_a_stream_event_is_a_difference() {
    let golden = sse(concat!(
        "data: {\"id\":\"a\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}}]}\n\n",
        "data: [DONE]\n\n"
    ));
    let actual = sse(concat!(
        "data: {\"id\":\"b\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}},",
        "{\"index\":1,\"delta\":{\"content\":\"Yo\"}}]}\n\n",
        "data: [DONE]\n\n"
    ));
    assert_eq!(
        diff(CHAT, &golden, &actual),
        [
            "stream event 0 (message): text at /choices/1/delta/content: missing in golden",
            "stream event 0 (message): /choices: golden has 1 items, actual has 2",
        ]
    );
}

fn sse_bytes(body: &[u8]) -> RecordedResponse {
    RecordedResponse {
        status: 200,
        headers: vec![(
            "content-type".to_owned(),
            "text/event-stream; charset=utf-8".to_owned(),
        )],
        payload: Payload::from_bytes(body),
        complete: true,
    }
}

#[test]
fn streams_that_differ_only_in_invalid_utf8_differ() {
    let golden = sse_bytes(b"data: {\"choices\":[{\"delta\":{\"content\":\"\xff\"}}]}\n\n");
    let actual = sse_bytes(b"data: {\"choices\":[{\"delta\":{\"content\":\"\xfe\"}}]}\n\n");
    assert_eq!(
        diff(CHAT, &golden, &actual),
        [
            "stream: golden is not valid UTF-8 from byte 39",
            "stream: actual is not valid UTF-8 from byte 39",
        ]
    );
    assert_eq!(diff(CHAT, &golden, &golden), Vec::<String>::new());
    let valid = sse(&chunk("a", "x"));
    assert_eq!(
        diff(CHAT, &valid, &actual),
        ["stream: actual is not valid UTF-8 from byte 39"]
    );
}
