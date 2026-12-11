// SPDX-License-Identifier: Apache-2.0
#![allow(dead_code)]

use std::path::PathBuf;

use omlx_parse::py::num::float_repr;
use omlx_parse::py::{PyDict, PyErr, PyErrKind, PyInt, PyValue};
use serde_json::{Map, Value, json};

pub fn golden_path(rel: &str) -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/conformance/goldens/unit/"
    ))
    .join(rel)
}

pub fn read_jsonl(rel: &str) -> Vec<Value> {
    let path = golden_path(rel);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.lines()
        .map(|line| serde_json::from_str(line).expect("golden line is JSON"))
        .collect()
}

pub fn from_wire(w: &Value) -> PyValue {
    match w {
        Value::Null => PyValue::None,
        Value::Bool(b) => PyValue::Bool(*b),
        Value::Number(n) => {
            PyValue::Int(PyInt::from_i64(n.as_i64().expect("plain numbers are i64")))
        }
        Value::String(s) => PyValue::Str(s.clone()),
        Value::Array(items) => PyValue::List(items.iter().map(from_wire).collect()),
        Value::Object(map) => {
            if map.len() == 1 {
                let (tag, x) = map.iter().next().expect("one entry");
                match tag.as_str() {
                    "$int" => {
                        let digits = x.as_str().expect("$int holds a string");
                        return PyValue::Int(PyInt::from_decimal(digits).expect("$int is decimal"));
                    }
                    "$float" => {
                        return PyValue::Float(match x.as_str().expect("$float holds a string") {
                            "nan" => f64::NAN,
                            "inf" => f64::INFINITY,
                            "-inf" => f64::NEG_INFINITY,
                            s => s.parse().expect("$float is a float repr"),
                        });
                    }
                    "$tuple" => {
                        let items = x.as_array().expect("$tuple holds a list");
                        return PyValue::Tuple(items.iter().map(from_wire).collect());
                    }
                    "$dict" => {
                        let mut dict = PyDict::new();
                        for pair in x.as_array().expect("$dict holds pairs") {
                            dict.insert(from_wire(&pair[0]), from_wire(&pair[1]))
                                .expect("$dict keys are hashable");
                        }
                        return PyValue::Dict(dict);
                    }
                    "$opaque" => {
                        return PyValue::Opaque(
                            x.as_str().expect("$opaque holds a name").to_string(),
                        );
                    }
                    _ => {}
                }
            }
            let mut dict = PyDict::new();
            for (k, x) in map {
                dict.insert(PyValue::Str(k.clone()), from_wire(x))
                    .expect("str keys are hashable");
            }
            PyValue::Dict(dict)
        }
    }
}

pub fn to_wire(v: &PyValue) -> Value {
    match v {
        PyValue::None => Value::Null,
        PyValue::Bool(b) => Value::Bool(*b),
        PyValue::Int(i) => match i.to_i64() {
            Some(n) => json!(n),
            None => json!({"$int": i.as_str()}),
        },
        PyValue::Float(x) => {
            let repr = if x.is_nan() {
                "nan".to_string()
            } else if x.is_infinite() {
                if *x > 0.0 { "inf" } else { "-inf" }.to_string()
            } else {
                float_repr(*x)
            };
            json!({"$float": repr})
        }
        PyValue::Str(s) => Value::String(s.clone()),
        PyValue::List(items) => Value::Array(items.iter().map(to_wire).collect()),
        PyValue::Tuple(items) => json!({"$tuple": items.iter().map(to_wire).collect::<Vec<_>>()}),
        PyValue::Dict(dict) => {
            let plain = dict
                .iter()
                .all(|(k, _)| matches!(k, PyValue::Str(s) if !s.starts_with('$')));
            if plain {
                let mut map = Map::new();
                for (k, x) in dict.iter() {
                    if let PyValue::Str(s) = k {
                        map.insert(s.clone(), to_wire(x));
                    }
                }
                Value::Object(map)
            } else {
                let pairs: Vec<Value> = dict
                    .iter()
                    .map(|(k, x)| json!([to_wire(k), to_wire(x)]))
                    .collect();
                json!({"$dict": pairs})
            }
        }
        PyValue::Opaque(name) => json!({"$opaque": name}),
    }
}

pub fn err_name(e: &PyErr) -> &'static str {
    e.kind.name()
}

pub fn raises(rec: &Value) -> Option<PyErrKind> {
    rec.get("raises")
        .and_then(Value::as_str)
        .map(|n| PyErrKind::from_name(n).unwrap_or_else(|| panic!("unknown error class {n}")))
}

pub fn arg<'a>(rec: &'a Value, name: &str) -> &'a Value {
    rec["args"].get(name).unwrap_or(&Value::Null)
}

pub fn arg_str<'a>(rec: &'a Value, name: &str) -> &'a str {
    arg(rec, name)
        .as_str()
        .unwrap_or_else(|| panic!("args.{name} is a string"))
}

pub fn label(rec: &Value) -> String {
    let s = rec["args"].to_string();
    s.chars().take(200).collect()
}

/// Runs every record of a golden file and fails with the first mismatches.
pub fn check_records(rel: &str, expected_len: usize, run: impl Fn(&Value) -> Result<Value, PyErr>) {
    let records = read_jsonl(rel);
    assert_eq!(records.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (i, rec) in records.iter().enumerate() {
        let got = run(rec);
        let ok = match (raises(rec), &got) {
            (Some(kind), Err(e)) => e.kind == kind,
            (None, Ok(v)) => *v == rec["out"],
            _ => false,
        };
        if !ok {
            let expected = rec.get("raises").unwrap_or(&rec["out"]);
            failures.push(format!(
                "{rel}#{i} args={} expected={expected} got={got:?}",
                label(rec)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} records differ:\n{}",
        failures.len(),
        records.len(),
        failures
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
pub mod tools;
