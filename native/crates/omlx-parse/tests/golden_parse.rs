// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{Replay, calls_to_wire, profile, text_and_calls, tools_arg};
use common::{arg, arg_str, check_records};
use omlx_parse::tools::parse::{
    extract_tool_calls_with_thinking, parse_qwen_tool_calls, parse_tool_calls,
    parse_tool_calls_with_thinking_fallback, sanitize_tool_call_markup,
};
use serde_json::{Value, json};

fn replay(rec: &Value) -> Replay {
    Replay::new(&rec["native"], &rec["k2"])
}

#[test]
fn parse_tool_calls_goldens() {
    check_records("tool_calls/parse_tool_calls.jsonl", 715, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        let result = parse_tool_calls(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref(),
            &replay(rec),
            None,
        );
        Ok(text_and_calls(&result))
    });
}

#[test]
fn parse_qwen_tool_calls_goldens() {
    check_records("tool_calls/parse_qwen_tool_calls.jsonl", 21, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        let (text, calls, errors) = parse_qwen_tool_calls(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref(),
            arg_str(rec, "finish_reason"),
            &replay(rec),
        );
        Ok(json!({"$tuple": [text, calls_to_wire(&calls), {"$tuple": errors}]}))
    });
}

#[test]
fn extract_tool_calls_with_thinking_goldens() {
    check_records(
        "tool_calls/extract_tool_calls_with_thinking.jsonl",
        43,
        |rec| {
            let tok = profile(arg(rec, "tokenizer"));
            let tools = tools_arg(rec);
            let out = extract_tool_calls_with_thinking(
                arg_str(rec, "thinking_content"),
                arg_str(rec, "regular_content"),
                tok.as_ref(),
                tools.as_ref(),
                arg(rec, "finish_reason").as_str(),
                &replay(rec),
            );
            Ok(json!({
                "cleaned_text": out.cleaned_text,
                "tool_calls": calls_to_wire(&out.tool_calls),
                "cleaned_thinking": out.cleaned_thinking,
                "tool_calls_from_thinking": out.tool_calls_from_thinking,
                "parse_errors": out.parse_errors,
            }))
        },
    );
}

#[test]
fn parse_tool_calls_with_thinking_fallback_goldens() {
    check_records(
        "tool_calls/parse_tool_calls_with_thinking_fallback.jsonl",
        6,
        |rec| {
            let tok = profile(arg(rec, "tokenizer"));
            let tools = tools_arg(rec);
            Ok(text_and_calls(&parse_tool_calls_with_thinking_fallback(
                arg_str(rec, "thinking_content"),
                arg_str(rec, "regular_content"),
                tok.as_ref(),
                tools.as_ref(),
                &replay(rec),
            )))
        },
    );
}

#[test]
fn sanitize_tool_call_markup_goldens() {
    check_records("tool_calls/sanitize_tool_call_markup.jsonl", 1, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        Ok(json!(sanitize_tool_call_markup(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref()
        )))
    });
}

fn parse_untyped(payload: &str) -> (String, Option<Vec<(String, String)>>) {
    let text = format!("<|tool_call_start|>{payload}<|tool_call_end|>");
    let (cleaned, calls) = parse_tool_calls(
        &text,
        None,
        None,
        &Replay::new(&Value::Null, &Value::Null),
        None,
    );
    let calls = calls.map(|calls| {
        calls
            .into_iter()
            .map(|c| (c.name, c.arguments))
            .collect::<Vec<_>>()
    });
    (cleaned, calls)
}

#[test]
fn hermes_payload_ending_in_a_multi_byte_char_after_an_open_paren_gives_no_call() {
    assert_eq!(parse_untyped("(\u{30d1}\u{30ea}"), (String::new(), None));
    assert_eq!(parse_untyped("f(x)\u{e9}"), (String::new(), None));
}

#[test]
fn hermes_call_with_a_multi_byte_comment_keeps_its_arguments() {
    let f_a1 = Some(vec![("f".to_owned(), r#"{"a": 1}"#.to_owned())]);
    assert_eq!(
        parse_untyped("f(a=1, # \u{30b3}\u{30e1}\u{30f3}\u{30c8}\n)"),
        (String::new(), f_a1.clone())
    );
    assert_eq!(
        parse_untyped("f(a=1) # \u{30b3}\u{30e1}\u{30f3}\u{30c8}"),
        (String::new(), f_a1)
    );
    assert_eq!(
        parse_untyped("f(a=lambda: 1 # \u{e9}\n)"),
        (
            String::new(),
            Some(vec![("f".to_owned(), r#"{"a": "lambda: 1"}"#.to_owned())])
        )
    );
}
