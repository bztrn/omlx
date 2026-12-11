// SPDX-License-Identifier: Apache-2.0
mod common;

use common::to_wire;
use omlx_parse::py::PyErrKind;
use omlx_parse::py::expr::{
    MAX_BRACKET_DEPTH, MAX_UNPARSE_DEPTH, ParseFailure, literal_eval, parse_eval,
    parse_eval_classified, str_repr, unparse,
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

#[test]
fn parse_eval_classified_tells_python_outside_the_subset_from_syntax_errors() {
    let valid_python = [
        "lambda: 1",
        "f'x'",
        "[x for x in y]",
        "{k: v for k, v in z}",
        "{x for x in z}",
        "(x for x in y)",
        "f(x for x in y)",
        "f(x := 1)",
        "y[x := 1]",
        "[x := 1]",
        "await x",
        "(yield)",
        "[x async for x in y]",
        "x if c else lambda: 1",
    ];
    for text in valid_python {
        let failure = parse_eval_classified(text).expect_err(text);
        assert!(
            matches!(&failure, ParseFailure::Unsupported(e) if e.kind == PyErrKind::SyntaxError),
            "{text}: {failure:?}"
        );
        assert_eq!(
            parse_eval(text).map_err(|e| e.kind),
            Err(PyErrKind::SyntaxError)
        );
    }
    let syntax_errors = [
        "1 +",
        "1 + lambda: 1",
        "f(a=x := 1)",
        "x := 1",
        "f(a, x for x in y)",
        "[*x for x in y]",
        "not lambda: 1",
        "yield",
        "f(a=yield)",
        "x if lambda: 1 else y",
    ];
    for text in syntax_errors {
        let failure = parse_eval_classified(text).expect_err(text);
        assert!(
            matches!(&failure, ParseFailure::Invalid(e) if e.kind == PyErrKind::SyntaxError),
            "{text}: {failure:?}"
        );
    }
}
