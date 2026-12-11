// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};
use omlx_config::{Loaded, Settings};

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
fn files_serialize_like_python() {
    let cases = cases("files.jsonl");
    assert_eq!(cases.len(), 128);
    let mut corrupt = 0;
    for case in &cases {
        let loaded = Settings::load_text(text(case, "input")).unwrap();
        let settings = match loaded {
            Loaded::Parsed(s) => {
                assert_eq!(field(case, "corrupt"), Some(&Value::Bool(false)));
                s
            }
            Loaded::Corrupt(s) => {
                corrupt += 1;
                assert_eq!(field(case, "corrupt"), Some(&Value::Bool(true)));
                s
            }
        };
        assert_eq!(
            &settings.to_json_string().unwrap(),
            text(case, "output"),
            "input {}",
            text(case, "input")
        );
    }
    assert_eq!(corrupt, 2);
}

#[test]
fn files_validate_like_python() {
    let cases = cases("files.jsonl");
    let mut with_errors = 0;
    for case in &cases {
        let settings = match Settings::load_text(text(case, "input")).unwrap() {
            Loaded::Parsed(s) | Loaded::Corrupt(s) => s,
        };
        let Some(Value::List(want)) = field(case, "errors") else {
            panic!("no errors field")
        };
        let want: Vec<&str> = want.iter().map(|m| m.as_str().unwrap()).collect();
        let got = settings.validate().unwrap();
        if !want.is_empty() {
            with_errors += 1;
        }
        assert_eq!(got, want, "input {}", text(case, "input"));
    }
    assert_eq!(with_errors, 54);
}
