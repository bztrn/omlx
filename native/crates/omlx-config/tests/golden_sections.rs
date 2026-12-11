// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};
use omlx_config::sections::section_round_trip;

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| pyjson::parse(line).unwrap())
        .collect()
}

fn field<'a>(case: &'a Value, key: &str) -> Option<&'a Value> {
    case.as_dict().unwrap().get(key)
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    field(case, key).and_then(Value::as_str).unwrap()
}

#[test]
fn sections_round_trip_like_python() {
    let cases = cases("sections.jsonl");
    assert_eq!(cases.len(), 135);
    for case in &cases {
        let input = pyjson::parse(text(case, "input")).unwrap();
        let got = section_round_trip(text(case, "section"), &input);
        match field(case, "output") {
            Some(Value::Str(want)) => assert_eq!(
                &pyjson::dumps_indent2(&got.unwrap()),
                want,
                "input {}",
                text(case, "input")
            ),
            _ => assert!(got.is_err(), "Python raised for {}", text(case, "input")),
        }
    }
}
