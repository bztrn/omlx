// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};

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

const BASE_TOKEN: &str = "{BASE}";

#[test]
fn files_save_like_python() {
    let cases = cases("files.jsonl");
    let mut compared = 0;
    for case in &cases {
        let Some(Value::Str(want)) = field(case, "saved") else {
            continue;
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        let base_text = base.to_str().unwrap();
        std::fs::write(
            base.join("settings.json"),
            text(case, "input").replace(BASE_TOKEN, base_text),
        )
        .unwrap();
        let mut settings = omlx_config::store::load(&base).unwrap();
        settings.save(&base).unwrap();
        let got = std::fs::read_to_string(base.join("settings.json"))
            .unwrap()
            .replace(base_text, BASE_TOKEN);
        assert_eq!(&got, want, "input {}", text(case, "input"));
        compared += 1;
    }
    assert_eq!(compared, 125);
}

#[test]
fn patches_like_python() {
    let cases = cases("patches.jsonl");
    assert_eq!(cases.len(), 6);
    for case in &cases {
        let tmp = tempfile::tempdir().unwrap();
        if let Some(Value::Str(before)) = field(case, "before") {
            std::fs::write(tmp.path().join("settings.json"), before).unwrap();
        }
        match text(case, "op") {
            "ensure_inference_auth_setting" => {
                omlx_config::store::ensure_inference_auth_setting(tmp.path()).unwrap()
            }
            _ => omlx_config::store::save_setting(
                tmp.path(),
                "integrations",
                "latest_transformers_enabled",
                Value::Bool(false),
            )
            .unwrap(),
        }
        let got = std::fs::read_to_string(tmp.path().join("settings.json")).unwrap();
        assert_eq!(&got, text(case, "after"));
    }
}
