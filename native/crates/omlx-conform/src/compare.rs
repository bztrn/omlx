// SPDX-License-Identifier: Apache-2.0
//! Compare a response with its golden: bytes for unary bodies, meaning for streams.

use std::collections::BTreeMap;

use omlx_ewp::sse::{SseItem, SseParser};
use serde_json::Value;

use crate::golden::RecordedResponse;
use crate::masks::{HeaderRule, Masks, Selection};

const SHOWN: usize = 200;

fn shorten(text: &str) -> String {
    if text.chars().count() <= SHOWN {
        return text.to_owned();
    }
    let head: String = text.chars().take(SHOWN).collect();
    format!("{head}...")
}

fn header_values(headers: &[(String, String)]) -> BTreeMap<String, Vec<&str>> {
    let mut values: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (name, value) in headers {
        values.entry(name.to_lowercase()).or_default().push(value);
    }
    values
}

fn compare_headers(
    masks: &Masks,
    golden: &RecordedResponse,
    actual: &RecordedResponse,
    out: &mut Vec<String>,
) {
    let golden = header_values(&golden.headers);
    let actual = header_values(&actual.headers);
    let names: std::collections::BTreeSet<&String> = golden.keys().chain(actual.keys()).collect();
    for name in names {
        let rule = masks.header_rule(name);
        let (want, got) = (golden.get(name), actual.get(name));
        let equal = match rule {
            HeaderRule::Ignore => true,
            HeaderRule::Mask => want.is_some() == got.is_some(),
            HeaderRule::Compare => want == got,
        };
        if !equal {
            out.push(format!("header {name}: golden {want:?} != actual {got:?}"));
        }
    }
}

fn first_difference(golden: &Value, actual: &Value, pointer: &mut String) -> Option<String> {
    match (golden, actual) {
        (Value::Object(want), Value::Object(got)) => {
            for (key, value) in want {
                let Some(other) = got.get(key) else {
                    return Some(format!("{pointer}/{key}: missing in actual"));
                };
                let length = pointer.len();
                pointer.push('/');
                pointer.push_str(key);
                let found = first_difference(value, other, pointer);
                pointer.truncate(length);
                if found.is_some() {
                    return found;
                }
            }
            got.keys()
                .find(|key| !want.contains_key(*key))
                .map(|key| format!("{pointer}/{key}: missing in golden"))
        }
        (Value::Array(want), Value::Array(got)) => {
            if want.len() != got.len() {
                return Some(format!(
                    "{pointer}: golden has {} items, actual has {}",
                    want.len(),
                    got.len()
                ));
            }
            want.iter()
                .zip(got)
                .enumerate()
                .find_map(|(index, (a, b))| {
                    let length = pointer.len();
                    pointer.push_str(&format!("/{index}"));
                    let found = first_difference(a, b, pointer);
                    pointer.truncate(length);
                    found
                })
        }
        _ if golden == actual => None,
        _ => Some(format!(
            "{pointer}: golden {} != actual {}",
            shorten(&golden.to_string()),
            shorten(&actual.to_string())
        )),
    }
}

/// The difference of two JSON documents, key order included, or `None`.
fn json_difference(golden: &Value, actual: &Value) -> Option<String> {
    if let Some(found) = first_difference(golden, actual, &mut String::new()) {
        return Some(found);
    }
    // Map equality ignores key order; the serialized text does not.
    let (want, got) = (golden.to_string(), actual.to_string());
    (want != got).then(|| "key order differs".to_owned())
}

#[derive(Debug, PartialEq)]
struct StreamEvent {
    name: String,
    skeleton: String,
    json: Option<Value>,
    deltas: Vec<(String, String)>,
}

/// Parse an SSE body into events with adjacent delta events folded together.
fn stream_events(body: &[u8], selection: &Selection<'_>) -> Vec<StreamEvent> {
    let mut parser = SseParser::new();
    let mut items = parser.push(body);
    items.extend(parser.push(b"\n\n"));
    let mut events: Vec<StreamEvent> = Vec::new();
    for item in items {
        let SseItem::Event { event, data } = item else {
            continue;
        };
        let mut next = match serde_json::from_str::<Value>(&data) {
            Ok(mut json) => {
                selection.mask(&mut json);
                let deltas = selection.take_deltas(&mut json);
                StreamEvent {
                    name: event,
                    skeleton: json.to_string(),
                    json: Some(json),
                    deltas,
                }
            }
            Err(_) => StreamEvent {
                name: event,
                skeleton: data,
                json: None,
                deltas: Vec::new(),
            },
        };
        match events.last_mut() {
            Some(last)
                if !next.deltas.is_empty()
                    && last.name == next.name
                    && last.skeleton == next.skeleton
                    && last.deltas.len() == next.deltas.len()
                    && last
                        .deltas
                        .iter()
                        .zip(&next.deltas)
                        .all(|(a, b)| a.0 == b.0) =>
            {
                for (kept, added) in last.deltas.iter_mut().zip(next.deltas.drain(..)) {
                    kept.1.push_str(&added.1);
                }
            }
            _ => events.push(next),
        }
    }
    events
}

fn delta_difference(golden: &[(String, String)], actual: &[(String, String)]) -> Option<String> {
    let want: BTreeMap<&str, &str> = golden
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let got: BTreeMap<&str, &str> = actual
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let pointers: std::collections::BTreeSet<&str> =
        want.keys().chain(got.keys()).copied().collect();
    pointers
        .into_iter()
        .find_map(|pointer| match (want.get(pointer), got.get(pointer)) {
            (Some(a), Some(b)) if a == b => None,
            (Some(a), Some(b)) => Some(format!(
                "text at {pointer} golden {:?} != actual {:?}",
                shorten(a),
                shorten(b)
            )),
            (Some(_), None) => Some(format!("text at {pointer}: missing in actual")),
            _ => Some(format!("text at {pointer}: missing in golden")),
        })
}

fn compare_streams(selection: &Selection<'_>, golden: &[u8], actual: &[u8], out: &mut Vec<String>) {
    // The parser replaces invalid UTF-8 with U+FFFD, so such bodies are compared as bytes.
    if golden != actual {
        let invalid: Vec<String> = [("golden", golden), ("actual", actual)]
            .into_iter()
            .filter_map(|(side, body)| {
                std::str::from_utf8(body).err().map(|error| {
                    format!(
                        "stream: {side} is not valid UTF-8 from byte {}",
                        error.valid_up_to()
                    )
                })
            })
            .collect();
        if !invalid.is_empty() {
            out.extend(invalid);
            return;
        }
    }
    let golden = stream_events(golden, selection);
    let actual = stream_events(actual, selection);
    for (index, (want, got)) in golden.iter().zip(&actual).enumerate() {
        let differences: Vec<String> = if want.name != got.name {
            vec![format!(
                "event name golden {} != actual {}",
                want.name, got.name
            )]
        } else {
            let skeleton = match (&want.json, &got.json) {
                (Some(a), Some(b)) => json_difference(a, b),
                _ if want.skeleton == got.skeleton => None,
                _ => Some(format!(
                    "data golden {:?} != actual {:?}",
                    shorten(&want.skeleton),
                    shorten(&got.skeleton)
                )),
            };
            delta_difference(&want.deltas, &got.deltas)
                .into_iter()
                .chain(skeleton)
                .collect()
        };
        if !differences.is_empty() {
            for difference in differences {
                out.push(format!(
                    "stream event {index} ({}): {difference}",
                    want.name
                ));
            }
            return;
        }
    }
    if golden.len() != actual.len() {
        out.push(format!(
            "stream: golden has {} events, actual has {}",
            golden.len(),
            actual.len()
        ));
    }
}

fn is_event_stream(response: &RecordedResponse) -> bool {
    response.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-type") && value.starts_with("text/event-stream")
    })
}

/// The differences between `actual` and `golden` for a request to `path`; empty when conformant.
pub fn compare(
    masks: &Masks,
    path: &str,
    golden: &RecordedResponse,
    golden_body: &[u8],
    actual: &RecordedResponse,
    actual_body: &[u8],
) -> Vec<String> {
    let mut out = Vec::new();
    if golden.status != actual.status {
        out.push(format!(
            "status: golden {} != actual {}",
            golden.status, actual.status
        ));
    }
    compare_headers(masks, golden, actual, &mut out);
    if !golden.complete {
        return out;
    }
    let selection = masks.select(path);
    if is_event_stream(golden) {
        compare_streams(&selection, golden_body, actual_body, &mut out);
        return out;
    }
    let parsed = (
        serde_json::from_slice::<Value>(golden_body),
        serde_json::from_slice::<Value>(actual_body),
    );
    if let (Ok(mut want), Ok(mut got)) = parsed {
        selection.mask(&mut want);
        selection.mask(&mut got);
        if let Some(difference) = json_difference(&want, &got) {
            out.push(format!("body {difference}"));
        }
    } else if golden_body != actual_body {
        out.push(format!(
            "body: golden {:?} != actual {:?}",
            shorten(&String::from_utf8_lossy(golden_body)),
            shorten(&String::from_utf8_lossy(actual_body))
        ));
    }
    out
}
