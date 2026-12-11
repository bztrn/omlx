// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{text_and_calls, tools_arg};
use common::{arg_str, check_records};
use omlx_parse::tools::dialects::{
    parse_attribute_function_tool_calls, parse_bracket_tool_calls, parse_hermes_tool_calls,
    parse_namespaced_tool_calls, parse_xml_tool_calls,
};

#[test]
fn xml_goldens() {
    check_records("tool_calls/_parse_xml_tool_calls.jsonl", 33, |rec| {
        let tools = tools_arg(rec);
        Ok(text_and_calls(&parse_xml_tool_calls(
            arg_str(rec, "text"),
            tools.as_ref(),
        )))
    });
}

#[test]
fn namespaced_goldens() {
    check_records("tool_calls/_parse_namespaced_tool_calls.jsonl", 3, |rec| {
        let tools = tools_arg(rec);
        Ok(text_and_calls(&parse_namespaced_tool_calls(
            arg_str(rec, "text"),
            arg_str(rec, "namespace"),
            tools.as_ref(),
        )))
    });
}

#[test]
fn attribute_function_goldens() {
    check_records(
        "tool_calls/_parse_attribute_function_tool_calls.jsonl",
        2,
        |rec| {
            let tools = tools_arg(rec);
            Ok(text_and_calls(&parse_attribute_function_tool_calls(
                arg_str(rec, "text"),
                tools.as_ref(),
                false,
            )))
        },
    );
}

#[test]
fn hermes_goldens() {
    check_records("tool_calls/_parse_hermes_tool_calls.jsonl", 8, |rec| {
        Ok(text_and_calls(&parse_hermes_tool_calls(arg_str(
            rec, "text",
        ))))
    });
}

#[test]
fn hermes_keeps_double_quoted_f_string_source_where_python_unparses_to_single_quotes() {
    let (text, calls) = parse_hermes_tool_calls(
        "Hi <|tool_call_start|>[write(a=f\"ls {d}\"), get_weather(city='\u{30d1}\u{30ea}')]<|tool_call_end|> bye",
    );
    assert_eq!(text, "Hi  bye");
    let calls = calls.expect("both calls are kept");
    let calls: Vec<(&str, &str)> = calls
        .iter()
        .map(|c| (c.name.as_str(), c.arguments.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("write", r#"{"a": "f\"ls {d}\""}"#),
            ("get_weather", "{\"city\": \"\u{30d1}\u{30ea}\"}"),
        ],
        "Python gives write {{\"a\": \"f'ls {{d}}'\"}}: ast.unparse normalizes the quotes"
    );
}

#[test]
fn bracket_goldens() {
    check_records("tool_calls/_parse_bracket_tool_calls.jsonl", 6, |rec| {
        Ok(text_and_calls(&parse_bracket_tool_calls(arg_str(
            rec, "text",
        ))))
    });
}

#[test]
fn hermes_drops_a_call_too_deep_to_render() {
    let chain = |n: usize| vec!["1"; n].join("+");
    let wrap = |body: String| format!("<|tool_call_start|>[f(a={body})]<|tool_call_end|>");
    let (text, calls) = parse_hermes_tool_calls(&wrap(chain(331)));
    assert_eq!(text, "");
    let calls = calls.expect("a 331-term chain renders");
    assert_eq!(
        calls[0].arguments,
        format!("{{\"a\": \"{}\"}}", vec!["1"; 331].join(" + "))
    );
    let deep = wrap(chain(332));
    let (text, calls) = parse_hermes_tool_calls(&deep);
    assert_eq!(text, deep);
    assert_eq!(calls, None);
}

#[test]
fn hermes_json_arguments_9990_levels_deep_parse_on_a_2_mib_stack() {
    let n = 9990;
    let text = format!(
        "<|tool_call_start|>{{\"name\": \"f\", \"arguments\": {{\"a\": {}{}}}}}<|tool_call_end|>",
        "[".repeat(n),
        "]".repeat(n)
    );
    let parsed = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || parse_hermes_tool_calls(&text))
        .expect("spawn")
        .join()
        .expect("no stack overflow");
    assert_eq!(parsed.0, "");
    let calls = parsed.1.expect("one call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "f");
    assert_eq!(calls[0].arguments.len(), 19_987);
}
