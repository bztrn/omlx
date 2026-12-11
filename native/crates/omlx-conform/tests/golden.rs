// SPDX-License-Identifier: Apache-2.0
//! The golden JSONL format.

use omlx_conform::golden::{self, Payload};

const LINE: &str = r#"{"test":"t.py::a","seq":0,"request":{"method":"GET","target":"/health","headers":[["host","testserver"]],"body":""},"response":{"status":200,"headers":[["content-type","application/json"]],"body":"{}"}}"#;

#[test]
fn payloads_keep_text_as_text_and_bytes_as_base64() {
    let text = Payload::from_bytes(b"hello");
    assert_eq!(
        (text.body.as_deref(), text.body_b64.as_deref()),
        (Some("hello"), None)
    );
    let binary = Payload::from_bytes(&[0xff, 0x00]);
    assert_eq!(
        (binary.body.as_deref(), binary.body_b64.as_deref()),
        (None, Some("/wA="))
    );
    assert_eq!(binary.to_bytes().unwrap(), [0xff, 0x00]);
    assert_eq!(Payload::default().to_bytes().unwrap(), Vec::<u8>::new());
    let both = Payload {
        body: Some("a".to_owned()),
        body_b64: Some("YQ==".to_owned()),
    };
    assert_eq!(
        both.to_bytes().unwrap_err().to_string(),
        "both body and body_b64 are present"
    );
}

#[test]
fn a_line_without_complete_is_complete() {
    let exchanges = golden::parse_jsonl(&format!("{LINE}\n\n"), "x.jsonl").unwrap();
    assert_eq!(exchanges.len(), 1);
    let exchange = &exchanges[0];
    assert_eq!((exchange.test.as_str(), exchange.seq), ("t.py::a", 0));
    assert_eq!(
        exchange.request.headers,
        [("host".to_owned(), "testserver".to_owned())]
    );
    assert!(exchange.response.complete);
    let encoded = serde_json::to_string(exchange).unwrap();
    assert_eq!(golden::parse_jsonl(&encoded, "y").unwrap(), exchanges);
}

#[test]
fn errors_name_the_file_and_line() {
    let error = golden::parse_jsonl(&format!("{LINE}\n{{\"test\":1}}\n"), "g.jsonl").unwrap_err();
    assert_eq!(error.to_string(), "g.jsonl:2");
}

#[test]
fn a_directory_loads_jsonl_files_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("b.jsonl"),
        LINE.replace("t.py::a", "t.py::b"),
    )
    .unwrap();
    std::fs::write(dir.path().join("a.jsonl"), LINE).unwrap();
    std::fs::write(dir.path().join("masks.json"), "{}").unwrap();
    let tests: Vec<String> = golden::load(dir.path())
        .unwrap()
        .into_iter()
        .map(|exchange| exchange.test)
        .collect();
    assert_eq!(tests, ["t.py::a", "t.py::b"]);
    assert_eq!(
        golden::load(&dir.path().join("b.jsonl")).unwrap()[0].test,
        "t.py::b"
    );
}
