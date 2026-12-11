// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value, float_repr};

#[test]
fn float_repr_matches_python_on_edges() {
    let cases = [
        (1e16, "1e+16"),
        (1e-5, "1e-05"),
        (5e-324, "5e-324"),
        (0.1 + 0.2, "0.30000000000000004"),
        (-0.0, "-0.0"),
        (f64::MAX, "1.7976931348623157e+308"),
        (123456789012345680.0, "1.2345678901234568e+17"),
        (0.0001, "0.0001"),
        (1e22, "1e+22"),
        (2.5, "2.5"),
        (f64::INFINITY, "inf"),
    ];
    for (x, want) in cases {
        assert_eq!(float_repr(x), want);
    }
}

#[test]
fn dumps_indent2_writes_python_specials_and_empty_containers() {
    let doc = pyjson::parse(r#"{"a": [1.0, NaN, -Infinity], "b": {}, "c": []}"#).unwrap();
    assert_eq!(
        pyjson::dumps_indent2(&doc),
        "{\n  \"a\": [\n    1.0,\n    NaN,\n    -Infinity\n  ],\n  \"b\": {},\n  \"c\": []\n}"
    );
    assert!(pyjson::parse("[\"\\ud800\"]").is_err());
    assert_eq!(pyjson::parse("1e400").unwrap(), Value::Float(f64::INFINITY));
}
