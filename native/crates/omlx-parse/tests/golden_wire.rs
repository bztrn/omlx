// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{from_wire, read_jsonl, to_wire};
use serde_json::Value;

const FILES: [&str; 21] = [
    "_coerce_param_value",
    "_gemma4_args_to_json_robust",
    "_json_value_end",
    "_marker_payloads",
    "_parse_attribute_function_tool_calls",
    "_parse_bracket_tool_calls",
    "_parse_gemma4_tool_call_fallback",
    "_parse_hermes_tool_calls",
    "_parse_namespaced_tool_calls",
    "_parse_xml_tool_calls",
    "_remap_tool_call_names",
    "_repair_json_value",
    "_serialize_tool_call_arguments",
    "_strip_marker_spans",
    "_wrap_naked_function_calls",
    "extract_tool_calls_with_thinking",
    "parse_qwen_tool_calls",
    "parse_tool_calls",
    "parse_tool_calls_with_thinking_fallback",
    "repair_parameter_open_tags",
    "sanitize_tool_call_markup",
];

fn round_trips(v: &Value) -> bool {
    to_wire(&from_wire(v)) == *v
}

#[test]
fn every_recorded_value_round_trips() {
    let mut checked = 0;
    for name in FILES {
        for rec in read_jsonl(&format!("tool_calls/{name}.jsonl")) {
            for (key, arg) in rec["args"].as_object().expect("args object") {
                if key != "tool_calls" && key != "tokenizer" {
                    assert!(round_trips(arg), "{name}.{key}: {arg}");
                    checked += 1;
                }
            }
            for entry in rec["native"]
                .as_array()
                .into_iter()
                .chain(rec["k2"].as_array())
                .flatten()
            {
                if let Some(result) = entry.get("result") {
                    assert!(round_trips(result), "{name} transcript: {result}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 1603);
}
