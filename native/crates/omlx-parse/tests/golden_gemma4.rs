// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{calls_from_wire, calls_to_wire, tools_arg};
use common::{arg, arg_str, check_records, read_jsonl, to_wire};
use omlx_parse::tools::gemma4::{
    gemma4_args_to_json_robust, parse_gemma4_tool_call_fallback, remap_tool_call_names,
};

#[test]
fn args_to_json_robust_goldens() {
    check_records("tool_calls/_gemma4_args_to_json_robust.jsonl", 24, |rec| {
        gemma4_args_to_json_robust(arg_str(rec, "args_str")).map(|v| to_wire(&v))
    });
}

#[test]
fn fallback_goldens() {
    check_records(
        "tool_calls/_parse_gemma4_tool_call_fallback.jsonl",
        32,
        |rec| parse_gemma4_tool_call_fallback(arg_str(rec, "text")).map(|v| to_wire(&v)),
    );
    let raising = read_jsonl("tool_calls/_parse_gemma4_tool_call_fallback.jsonl")
        .iter()
        .filter(|rec| rec.get("raises").is_some())
        .count();
    assert_eq!(raising, 5);
}

#[test]
fn remap_tool_call_names_goldens() {
    let records = read_jsonl("tool_calls/_remap_tool_call_names.jsonl");
    assert_eq!(records.len(), 8);
    for (n, rec) in records.iter().enumerate() {
        let mut calls = calls_from_wire(arg(rec, "tool_calls"));
        remap_tool_call_names(&mut calls, tools_arg(rec).as_ref());
        assert_eq!(
            calls_to_wire(&Some(calls)),
            rec["tool_calls_after"],
            "record {n}"
        );
    }
}
