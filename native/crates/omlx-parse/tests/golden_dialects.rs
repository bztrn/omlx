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
    check_records("tool_calls/_parse_hermes_tool_calls.jsonl", 13, |rec| {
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

fn hermes_calls(payload: &str) -> Option<Vec<(String, String)>> {
    let text = format!("Hi <|tool_call_start|>{payload}<|tool_call_end|> bye");
    let (cleaned, calls) = parse_hermes_tool_calls(&text);
    match calls {
        None => {
            assert_eq!(cleaned, text);
            None
        }
        Some(calls) => {
            assert_eq!(cleaned, "Hi  bye");
            Some(calls.into_iter().map(|c| (c.name, c.arguments)).collect())
        }
    }
}

fn calls(pairs: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
    Some(
        pairs
            .iter()
            .map(|(n, a)| ((*n).to_owned(), (*a).to_owned()))
            .collect(),
    )
}

#[test]
fn hermes_list_with_a_syntax_error_in_one_element_gives_no_call() {
    for payload in [
        "[f(a=1 +), g(b=2)]",
        "[f(x)\u{e9}, g(a=1)]",
        "[f(a=lambda: 1), g(b=1 +)]",
        "[g(b=1 +), f(a=lambda: 1)]",
        "[f(a=f'x'), g(b=1 +)]",
        "[f(a=lambda: 1, 2), g(b=2)]",
        "[f(a=lambda: 1,, b=1), g(b=2)]",
        "[f(a=lambda: 1, lambda=2), g(b=2)]",
        "[f(**b, *a, c=lambda: 1), g(b=2)]",
        "[f(a=1 + lambda: 1), g(b=2)]",
        "[f(a=x := 1), g(b=2)]",
        "[f(a=lambda: 1), g(b=2)] x",
        "[f(a=lambda: 1),, g()]",
        "[f(***x, b=lambda: 1)]",
        "[f(None=lambda: 1)]",
        "[f(a=lambda: 1), g(x for x in y, 1)]",
        "[f(a=lambda: 1), g(x for x in y,)]",
        "[f(a=lambda: 1), g(yield)]",
    ] {
        assert_eq!(hermes_calls(payload), None, "{payload}");
    }
}

#[test]
fn hermes_list_with_unsupported_values_keeps_every_call_python_keeps() {
    let cases = [
        (
            "[f(a=lambda: 1), g(b=2)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#), ("g", r#"{"b": 2}"#)]),
        ),
        (
            "[f(a=x if c else lambda: 1), g(b=2)]",
            calls(&[
                ("f", r#"{"a": "x if c else lambda: 1"}"#),
                ("g", r#"{"b": 2}"#),
            ]),
        ),
        (
            "[f(*a, **b, c=lambda: 1), g(b=2)]",
            calls(&[("f", r#"{"c": "lambda: 1"}"#), ("g", r#"{"b": 2}"#)]),
        ),
        ("[lambda: 1, g(b=2)]", calls(&[("g", r#"{"b": 2}"#)])),
        (
            "[f(x)(a=lambda: 1), g(b=2)]",
            calls(&[("g", r#"{"b": 2}"#)]),
        ),
        (
            "[f(a=lambda: 1) + 1, g(b=2)]",
            calls(&[("g", r#"{"b": 2}"#)]),
        ),
        (
            "[f(x := 1), g(b=2)]",
            calls(&[("f", "{}"), ("g", r#"{"b": 2}"#)]),
        ),
        ("f(a=await x)", calls(&[("f", r#"{"a": "await x"}"#)])),
        (
            "f(a=[x async for x in y])",
            calls(&[("f", r#"{"a": "[x async for x in y]"}"#)]),
        ),
        (
            "f(a={k: v for k, v in z})",
            calls(&[("f", r#"{"a": "{k: v for k, v in z}"}"#)]),
        ),
        (
            "[x := 1, f(a=lambda: 1)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[*x, f(a=lambda: 1)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1), ]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(* x, b=lambda: 1)]",
            calls(&[("f", r#"{"b": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1, b={'k': 'v:=1'})]",
            calls(&[("f", r#"{"a": "lambda: 1", "b": {"k": "v:=1"}}"#)]),
        ),
        (
            "[f(a=lambda: 1) # \u{e9}\n, g(b=2)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#), ("g", r#"{"b": 2}"#)]),
        ),
        (
            "[f(a=lambda: 1, b=1 if x else 2)]",
            calls(&[("f", r#"{"a": "lambda: 1", "b": "1 if x else 2"}"#)]),
        ),
        (
            "[f(a=lambda: 1), (x for x in y)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1), (lambda: 2)()]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1), (yield)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1), g(x for x in y)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#), ("g", "{}")]),
        ),
        (
            "[f(a=lambda: 1), x + (lambda: 2)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
        (
            "[f(a=lambda: 1), g(x)(lambda: 2)]",
            calls(&[("f", r#"{"a": "lambda: 1"}"#)]),
        ),
    ];
    for (payload, expected) in cases {
        assert_eq!(hermes_calls(payload), expected, "{payload}");
    }
}

#[test]
fn hermes_keeps_an_unsupported_value_that_itself_holds_a_syntax_error() {
    assert_eq!(
        hermes_calls("[f(a=lambda: 1 +), g(b=2)]"),
        calls(&[("f", r#"{"a": "lambda: 1 +"}"#), ("g", r#"{"b": 2}"#)]),
        "Python keeps no call: ast.parse rejects the whole list"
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
