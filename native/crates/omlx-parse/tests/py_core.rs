// SPDX-License-Identifier: Apache-2.0
mod common;

use common::to_wire;
use omlx_parse::py::json::{MAX_DEPTH, dumps, loads, raw_decode};
use omlx_parse::py::num::{float_repr, parse_float, parse_int};
use omlx_parse::py::text::{char_len, char_prefix, char_to_byte, is_space, is_word, py_strip};
use omlx_parse::py::{PyDict, PyErrKind, PyInt, PyValue};
use serde_json::json;

fn s(v: &str) -> PyValue {
    PyValue::Str(v.to_string())
}

fn int(v: i64) -> PyValue {
    PyValue::Int(PyInt::from_i64(v))
}

#[test]
fn is_space_matches_python() {
    for cp in 0..=0x10FFFFu32 {
        if let Some(c) = char::from_u32(cp) {
            let expected = c.is_whitespace() || (0x1c..=0x1f).contains(&cp);
            assert_eq!(is_space(c), expected, "U+{cp:04X}");
        }
    }
    assert!(is_space('\u{3000}'));
    assert!(is_space('\u{1c}'));
    assert!(!is_space('\u{200b}'));
    assert_eq!(py_strip("\u{1c} a b\u{3000}\u{1f}"), "a b");
}

#[test]
fn word_class_and_char_helpers() {
    assert!(is_word('_') && is_word('a') && is_word('数') && is_word('٣') && is_word('²'));
    assert!(!is_word('-') && !is_word(' ') && !is_word('｜'));
    assert_eq!(char_len("a数b"), 3);
    assert_eq!(char_to_byte("a数b", 2), 4);
    assert_eq!(char_to_byte("a数b", 9), 5);
    assert_eq!(char_prefix("<｜DSML｜", 2), "<｜");
}

#[test]
fn float_repr_matches_python() {
    let cases: [(f64, &str); 16] = [
        (0.1, "0.1"),
        (1e16, "1e+16"),
        (1e-5, "1e-05"),
        (0.0001, "0.0001"),
        (123456789012345680.0, "1.2345678901234568e+17"),
        (1.0, "1.0"),
        (-0.0, "-0.0"),
        (2.5, "2.5"),
        (1e15, "1000000000000000.0"),
        (5e-324, "5e-324"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (0.1 + 0.2, "0.30000000000000004"),
        (1.0 / 3.0, "0.3333333333333333"),
        (100.0, "100.0"),
        (1e22, "1e+22"),
        (9007199254740993.0, "9007199254740992.0"),
    ];
    for (x, want) in cases {
        assert_eq!(float_repr(x), want);
    }
}

#[test]
fn dict_merges_equal_keys_like_python() {
    let mut d = PyDict::new();
    d.insert(int(1), s("a")).unwrap();
    d.insert(PyValue::Bool(true), s("b")).unwrap();
    d.insert(PyValue::Float(1.0), s("c")).unwrap();
    d.insert(s("k"), s("v")).unwrap();
    let pairs: Vec<_> = d.iter().map(|(k, v)| (to_wire(k), to_wire(v))).collect();
    assert_eq!(
        pairs,
        vec![(json!(1), json!("c")), (json!("k"), json!("v"))]
    );
    let err = d.insert(PyValue::List(vec![]), s("x")).unwrap_err();
    assert_eq!(err.kind, PyErrKind::TypeError);
}

#[test]
fn parse_int_matches_python() {
    let ok = [
        (" 12 ", "12"),
        ("1_000", "1000"),
        ("٣", "3"),
        ("+7", "7"),
        ("-0", "0"),
        ("00012", "12"),
        ("\u{3000}12\u{3000}", "12"),
        ("12\u{85}", "12"),
        ("\t12\n", "12"),
        ("99999999999999999999999", "99999999999999999999999"),
    ];
    for (text, want) in ok {
        assert_eq!(parse_int(text).unwrap().as_str(), want, "{text:?}");
    }
    for text in [
        "1.0", "0x10", "1__0", "_1", "12\u{1c}", "\u{1c}12", "", "abc",
    ] {
        assert_eq!(
            parse_int(text).unwrap_err().kind,
            PyErrKind::ValueError,
            "{text:?}"
        );
    }
    assert!(parse_int(&"9".repeat(4300)).is_ok());
    assert!(parse_int(&"9".repeat(4301)).is_err());
}

#[test]
fn parse_float_matches_python() {
    let ok = [
        ("٣.٥", 3.5),
        (".5", 0.5),
        ("5.", 5.0),
        ("1e3", 1000.0),
        ("1_0.5", 10.5),
        (" 2.5\n", 2.5),
        ("\u{3000}12\u{3000}", 12.0),
    ];
    for (text, want) in ok {
        assert_eq!(parse_float(text).unwrap(), want, "{text:?}");
    }
    assert_eq!(parse_float("inf").unwrap(), f64::INFINITY);
    assert_eq!(parse_float("-INF").unwrap(), f64::NEG_INFINITY);
    assert_eq!(parse_float("infinity").unwrap(), f64::INFINITY);
    assert!(parse_float("nAn").unwrap().is_nan());
    for text in ["abc", "1e", "0x1p3", "12\u{1c}", ""] {
        assert_eq!(
            parse_float(text).unwrap_err().kind,
            PyErrKind::ValueError,
            "{text:?}"
        );
    }
}

#[test]
fn json_dumps_matches_python() {
    let v = loads(r#"{"a": [1, 2.5, null, true], "f": -0.0, "g": 1000000000000000000000000000000, "h": 1e16}"#, true).unwrap();
    assert_eq!(
        dumps(&v).unwrap(),
        r#"{"a": [1, 2.5, null, true], "f": -0.0, "g": 1000000000000000000000000000000, "h": 1e+16}"#
    );
    let text = s("x\"\\\n\r\t\u{8}\u{c}\u{1}\u{7f}\u{2028}é");
    assert_eq!(
        dumps(&text).unwrap(),
        "\"x\\\"\\\\\\n\\r\\t\\b\\f\\u0001\u{7f}\u{2028}é\""
    );
    let specials = PyValue::List(vec![
        PyValue::Float(f64::NAN),
        PyValue::Float(f64::INFINITY),
        PyValue::Float(f64::NEG_INFINITY),
    ]);
    assert_eq!(dumps(&specials).unwrap(), "[NaN, Infinity, -Infinity]");
    let mut keys = PyDict::new();
    keys.insert(PyValue::Float(2.5), int(1)).unwrap();
    keys.insert(PyValue::None, int(2)).unwrap();
    keys.insert(PyValue::Bool(false), int(3)).unwrap();
    assert_eq!(
        dumps(&PyValue::Dict(keys)).unwrap(),
        r#"{"2.5": 1, "null": 2, "false": 3}"#
    );
    let mut bad = PyDict::new();
    bad.insert(PyValue::Tuple(vec![int(1)]), int(1)).unwrap();
    let err = dumps(&PyValue::Dict(bad)).unwrap_err();
    assert_eq!(err.kind, PyErrKind::TypeError);
    assert!(
        err.message
            .starts_with("keys must be str, int, float, bool or None")
    );
    assert_eq!(
        dumps(&PyValue::Tuple(vec![int(1), s("a")])).unwrap(),
        r#"[1, "a"]"#
    );
}

#[test]
fn json_loads_matches_python() {
    assert_eq!(
        to_wire(&loads(r#"{"a": 1, "a": 2, "b": 3}"#, true).unwrap()),
        json!({"a": 2, "b": 3})
    );
    assert_eq!(to_wire(&loads("-0", true).unwrap()), json!(0));
    assert_eq!(
        to_wire(&loads("1E5", true).unwrap()),
        json!({"$float": "100000.0"})
    );
    assert_eq!(
        to_wire(&loads("1e400", true).unwrap()),
        json!({"$float": "inf"})
    );
    assert_eq!(
        to_wire(&loads("[NaN, -Infinity]", true).unwrap()),
        json!([{"$float": "nan"}, {"$float": "-inf"}])
    );
    assert_eq!(to_wire(&loads(r#""😀""#, true).unwrap()), json!("😀"));
    assert_eq!(to_wire(&loads(" \n[1]\t", true).unwrap()), json!([1]));
    for bad in [
        "01",
        "1.",
        "[1,]",
        "\"abc",
        "\u{feff}[]",
        "[] x",
        "  ",
        "\"a\u{1}\"",
        "",
    ] {
        assert_eq!(
            loads(bad, true).unwrap_err().kind,
            PyErrKind::ValueError,
            "{bad:?}"
        );
    }
    assert_eq!(
        to_wire(&loads("\"a\u{1}\"", false).unwrap()),
        json!("a\u{1}")
    );
    assert!(loads(&"9".repeat(4300), true).is_ok());
    assert_eq!(
        loads(&"9".repeat(4301), true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(loads(&deep(MAX_DEPTH), true).is_ok());
    assert_eq!(
        loads(&deep(MAX_DEPTH + 1), true).unwrap_err().kind,
        PyErrKind::RecursionError
    );
}

#[test]
fn json_raw_decode_matches_python() {
    let (v, end) = raw_decode(r#"{"a": 1} tail"#, 0, true).unwrap();
    assert_eq!((to_wire(&v), end), (json!({"a": 1}), 8));
    let (v, end) = raw_decode("x [1, 2]", 2, true).unwrap();
    assert_eq!((to_wire(&v), end), (json!([1, 2]), 8));
    assert_eq!(
        raw_decode(" [1]", 0, true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let control = "[\"a\u{1}\"]";
    assert_eq!(
        raw_decode(control, 0, true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let (v, end) = raw_decode(control, 0, false).unwrap();
    assert_eq!((to_wire(&v), end), (json!(["a\u{1}"]), 6));
}

#[test]
fn deepest_decoded_values_drop_on_a_256_kib_stack() {
    let lists = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    let dicts = format!("{}1{}", "{\"a\": ".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
    for text in [lists, dicts] {
        let value = loads(&text, true).expect("MAX_DEPTH levels decode");
        let dropped = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || drop(value))
            .expect("spawn")
            .join();
        assert!(dropped.is_ok());
    }
}
