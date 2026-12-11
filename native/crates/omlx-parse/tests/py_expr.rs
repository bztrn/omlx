// SPDX-License-Identifier: Apache-2.0
mod common;

use common::to_wire;
use omlx_parse::py::PyErrKind;
use omlx_parse::py::expr::{
    MAX_BRACKET_DEPTH, MAX_UNPARSE_DEPTH, literal_eval, parse_eval, str_repr, unparse,
};
use serde_json::json;

#[test]
fn literal_eval_matches_python() {
    let cases = [
        ("0x1F", json!(31)),
        ("1_000", json!(1000)),
        ("1e3", json!({"$float": "1000.0"})),
        ("2j", json!({"$opaque": "complex"})),
        ("1+2j", json!({"$opaque": "complex"})),
        ("b'abc'", json!({"$opaque": "bytes"})),
        ("{1, 2}", json!({"$opaque": "set"})),
        ("...", json!({"$opaque": "ellipsis"})),
        ("'a' 'b'", json!("ab")),
        ("-(1)", json!(-1)),
        (
            "(1, 'x', [None, True])",
            json!({"$tuple": [1, "x", [null, true]]}),
        ),
        ("{'a': 1, 'a': 2}", json!({"a": 2})),
        ("{1: 'a', True: 'b'}", json!({"$dict": [[1, "b"]]})),
        ("  [1]", json!([1])),
        ("'\\u00e9\\n'", json!("é\n")),
    ];
    for (text, want) in cases {
        assert_eq!(to_wire(&literal_eval(text).unwrap()), want, "{text}");
    }
    let errors = [
        ("- -1", PyErrKind::ValueError),
        ("1+1", PyErrKind::ValueError),
        ("x", PyErrKind::ValueError),
        ("{[1]: 2}", PyErrKind::TypeError),
        ("1 +", PyErrKind::SyntaxError),
        ("(1", PyErrKind::SyntaxError),
    ];
    for (text, kind) in errors {
        assert_eq!(literal_eval(text).unwrap_err().kind, kind, "{text}");
    }
}

#[test]
fn unparse_matches_python() {
    let cases = [
        ("1 + 1", "1 + 1"),
        ("2**-1", "2 ** (-1)"),
        ("--1", "--1"),
        ("u'x'", "u'x'"),
        (r"r'\d'", r"'\\d'"),
        ("0x1F", "31"),
        ("x and y or z", "x and y or z"),
        ("a if b else c", "a if b else c"),
        ("f(*a)", "f(*a)"),
        ("f(**k)", "f(**k)"),
        ("os.path.join('a', b=2)", "os.path.join('a', b=2)"),
        ("[1, (2, 3)]", "[1, (2, 3)]"),
        ("d['k'][1:2]", "d['k'][1:2]"),
        ("-2**2", "-2 ** 2"),
        ("1e400", "1e309"),
    ];
    for (text, want) in cases {
        assert_eq!(unparse(&parse_eval(text).unwrap()).unwrap(), want, "{text}");
    }
}

#[test]
fn str_repr_matches_python() {
    assert_eq!(str_repr("a"), "'a'");
    assert_eq!(str_repr("it's"), "\"it's\"");
    assert_eq!(str_repr("a'b\"c"), "'a\\'b\"c'");
    assert_eq!(str_repr("x\n\t\\é\u{7}"), "'x\\n\\t\\\\é\\x07'");
}

#[test]
fn hermes_depth_limits() {
    let nested = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    assert!(parse_eval(&nested(MAX_BRACKET_DEPTH)).is_ok());
    assert_eq!(
        parse_eval(&nested(MAX_BRACKET_DEPTH + 1)).unwrap_err().kind,
        PyErrKind::SyntaxError
    );
    let chain = |n: usize| vec!["1"; n].join("+");
    let long = parse_eval(&chain(9996)).unwrap();
    assert_eq!(unparse(&long).unwrap_err().kind, PyErrKind::RecursionError);
    assert_eq!(MAX_UNPARSE_DEPTH, 330);
    assert_eq!(
        unparse(&parse_eval(&chain(331)).unwrap()).unwrap().len(),
        331 * 4 - 3
    );
    assert_eq!(
        unparse(&parse_eval(&chain(332)).unwrap()).unwrap_err().kind,
        PyErrKind::RecursionError
    );
}
