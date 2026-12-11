// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records, from_wire, to_wire};
use omlx_parse::py::PyValue;
use omlx_parse::tools::coerce::{
    build_tool_call, coerce_param_value, repair_json_value, serialize_tool_call_arguments,
};
use serde_json::{Value, json};

fn props(rec: &Value) -> omlx_parse::py::PyDict {
    match &mut from_wire(arg(rec, "props")) {
        PyValue::Dict(d) => std::mem::take(d),
        other => panic!("props is a dict, got {other:?}"),
    }
}

#[test]
fn serialize_tool_call_arguments_goldens() {
    check_records(
        "tool_calls/_serialize_tool_call_arguments.jsonl",
        34,
        |rec| serialize_tool_call_arguments(&from_wire(arg(rec, "arguments"))).map(|s| json!(s)),
    );
}

#[test]
fn coerce_param_value_goldens() {
    check_records("tool_calls/_coerce_param_value.jsonl", 20, |rec| {
        Ok(to_wire(&coerce_param_value(
            arg_str(rec, "val"),
            arg_str(rec, "key"),
            &props(rec),
            arg_str(rec, "func_name"),
        )))
    });
}

#[test]
fn repair_json_value_goldens() {
    check_records("tool_calls/_repair_json_value.jsonl", 3, |rec| {
        Ok(repair_json_value(arg_str(rec, "val")).map_or(Value::Null, |v| to_wire(&v)))
    });
}

#[test]
fn coerce_numbers_like_python() {
    let props = match &mut from_wire(&json!({
        "n": {"type": "number"},
        "i": {"type": "integer"},
        "s": {"type": "string"},
        "u": {"type": ["integer", "null"]}
    })) {
        PyValue::Dict(d) => std::mem::take(d),
        _ => unreachable!(),
    };
    let cases = [
        ("n", "1e400", json!({"$float": "inf"})),
        ("n", "3.0", json!(3)),
        ("n", "2.5", json!({"$float": "2.5"})),
        ("n", "1_000", json!(1000)),
        ("i", "007", json!(7)),
        ("i", "3.0", json!({"$float": "3.0"})),
        ("i", "\u{663}", json!(3)),
        ("n", "NaN", json!({"$float": "nan"})),
        ("n", "-0.0", json!(0)),
        ("s", "\"SF\"", json!("SF")),
        ("u", "5", json!(5)),
        ("u", "\"x\"", json!("\"x\"")),
        (
            "i",
            "99999999999999999999999",
            json!({"$int": "99999999999999999999999"}),
        ),
    ];
    for (key, val, want) in cases {
        assert_eq!(
            to_wire(&coerce_param_value(val, key, &props, "f")),
            want,
            "{key} {val:?}"
        );
    }
}

#[test]
fn build_tool_call_drops_unserializable_arguments() {
    let call = build_tool_call("f", &from_wire(&json!({"a": [1, {"$float": "nan"}]}))).unwrap();
    assert_eq!(call.arguments, "{\"a\": [1, NaN]}");
    assert_eq!(
        build_tool_call("f", &from_wire(&json!([1, 2])))
            .unwrap()
            .arguments,
        "{}"
    );
    let opaque = from_wire(&json!({"a": {"$opaque": "object"}}));
    assert!(build_tool_call("f", &opaque).is_none());
}
