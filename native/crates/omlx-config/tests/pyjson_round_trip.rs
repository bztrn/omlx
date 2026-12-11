// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};

const FILES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings/files.jsonl"
);

#[test]
fn python_indent2_documents_round_trip() {
    let text = std::fs::read_to_string(FILES).unwrap();
    let mut documents = 0;
    for line in text.lines() {
        let Value::Dict(case) = pyjson::parse(line).unwrap() else {
            panic!("row is not an object")
        };
        for key in ["output", "saved"] {
            if let Some(Value::Str(doc)) = case.get(key) {
                assert_eq!(&pyjson::dumps_indent2(&pyjson::parse(doc).unwrap()), doc);
                documents += 1;
            }
        }
    }
    assert_eq!(documents, 128 + 125);
}
