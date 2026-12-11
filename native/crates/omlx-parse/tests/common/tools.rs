// SPDX-License-Identifier: Apache-2.0
use std::sync::Mutex;

use omlx_parse::py::{PyErr, PyErrKind, PyValue};
use omlx_parse::tools::{ExternalParsers, NativeParser, TokenizerProfile, ToolCall};
use serde_json::{Value, json};

use super::from_wire;

/// The recorded tokenizer, or `None` for a `null` tokenizer.
pub fn profile(w: &Value) -> Option<TokenizerProfile> {
    let map = w.as_object()?;
    let text = |k: &str| map.get(k).and_then(Value::as_str).map(str::to_string);
    Some(TokenizerProfile {
        has_tool_calling: map.get("has_tool_calling").and_then(Value::as_bool),
        tool_call_start: text("tool_call_start"),
        tool_call_end: text("tool_call_end"),
        chat_template: text("chat_template"),
        think_start: text("think_start"),
        name_or_path: text("name_or_path"),
        tool_parser: match map.get("tool_parser") {
            Some(Value::Object(p)) => Some(NativeParser {
                module: p.get("module").and_then(Value::as_str).map(str::to_string),
            }),
            _ => None,
        },
    })
}

/// Answers external parser calls from recorded transcripts, in call order.
pub struct Replay {
    native: Vec<Value>,
    k2: Vec<Value>,
    cursor: Mutex<(usize, usize)>,
}

impl Replay {
    pub fn new(native: &Value, k2: &Value) -> Self {
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        Self {
            native: list(native),
            k2: list(k2),
            cursor: Mutex::new((0, 0)),
        }
    }

    /// Starts both transcripts again from their first entry.
    pub fn restart(&self) {
        *self.cursor.lock().expect("cursor lock") = (0, 0);
    }

    /// Whether every recorded native call was made.
    pub fn native_exhausted(&self) -> bool {
        self.cursor.lock().expect("cursor lock").0 == self.native.len()
    }

    fn answer(entries: &[Value], index: usize, text: &str) -> Result<PyValue, PyErr> {
        let entry = entries
            .get(index)
            .unwrap_or_else(|| panic!("no transcript entry {index} for {text:?}"));
        assert_eq!(
            entry["text"].as_str(),
            Some(text),
            "external call {index} text matches the transcript"
        );
        if let Some(name) = entry.get("raises").and_then(Value::as_str) {
            let kind = PyErrKind::from_name(name).unwrap_or(PyErrKind::ValueError);
            return Err(PyErr::new(kind, "replayed"));
        }
        Ok(from_wire(&entry["result"]))
    }
}

impl ExternalParsers for Replay {
    fn native(&self, text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        let index = {
            let mut cursor = self.cursor.lock().expect("cursor lock");
            cursor.0 += 1;
            cursor.0 - 1
        };
        Self::answer(&self.native, index, text)
    }

    fn k2_groups(&self, text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        let index = {
            let mut cursor = self.cursor.lock().expect("cursor lock");
            cursor.1 += 1;
            cursor.1 - 1
        };
        Self::answer(&self.k2, index, text)
    }
}

pub fn call_to_wire(c: &ToolCall) -> Value {
    json!({"$call": [c.name, c.arguments]})
}

pub fn calls_to_wire(calls: &Option<Vec<ToolCall>>) -> Value {
    match calls {
        None => Value::Null,
        Some(list) => Value::Array(list.iter().map(call_to_wire).collect()),
    }
}

pub fn calls_from_wire(w: &Value) -> Vec<ToolCall> {
    w.as_array()
        .expect("tool_calls is a list")
        .iter()
        .map(|c| ToolCall {
            name: c["$call"][0].as_str().expect("call name").to_string(),
            arguments: c["$call"][1].as_str().expect("call arguments").to_string(),
        })
        .collect()
}

/// `(text, calls)` as the extractor encodes the tuple.
pub fn text_and_calls(result: &(String, Option<Vec<ToolCall>>)) -> Value {
    json!({"$tuple": [result.0, calls_to_wire(&result.1)]})
}

/// The `tools` argument, `None` when absent or `null`.
pub fn tools_arg(rec: &Value) -> Option<PyValue> {
    match rec["args"].get("tools") {
        None | Some(Value::Null) => None,
        Some(v) => Some(from_wire(v)),
    }
}
