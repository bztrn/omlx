// SPDX-License-Identifier: Apache-2.0
use omlx_auth::{
    SessionSigner, compare_keys, fingerprint_key, validate_api_key, verify_any_api_key,
    verify_api_key,
};
use serde_json::Value;

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/session_tokens"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn s(case: &Value, key: &str) -> String {
    case[key].as_str().unwrap().to_string()
}

#[test]
fn signs_like_itsdangerous() {
    let cases = cases("sign.jsonl");
    assert_eq!(cases.len(), 48);
    for case in &cases {
        let signer = SessionSigner::new(&s(case, "key"));
        let token = signer.create_session_token(
            case["remember"].as_bool().unwrap(),
            case["ts"].as_u64().unwrap(),
        );
        assert_eq!(token, s(case, "token"));
    }
}

#[test]
fn verifies_like_python() {
    let cases = cases("verify.jsonl");
    assert_eq!(cases.len(), 315);
    let (mut accepted, mut raised) = (0, 0);
    for case in &cases {
        let signer = SessionSigner::new(&s(case, "key"));
        let got = signer.verify_session_token(
            &s(case, "token"),
            case["max_age"].as_u64().unwrap(),
            case["now"].as_u64().unwrap(),
        );
        let want = match &case["valid"] {
            Value::Bool(b) => *b,
            _ => {
                raised += 1;
                false
            }
        };
        accepted += usize::from(got);
        assert_eq!(got, want, "{case}");
    }
    assert_eq!((accepted, raised), (124, 16));
}

#[test]
fn api_keys_like_python() {
    let cases = cases("api_keys.jsonl");
    assert_eq!(cases.len(), 110);
    for case in &cases {
        match case["op"].as_str().unwrap() {
            "validate" => {
                let got = validate_api_key(&s(case, "key"));
                assert_eq!(got.is_ok(), case["valid"].as_bool().unwrap(), "{case}");
                assert_eq!(got.err().unwrap_or(""), s(case, "message"), "{case}");
            }
            "fingerprint" => assert_eq!(fingerprint_key(&s(case, "key")), s(case, "fingerprint")),
            "verify" => {
                let (p, e) = (s(case, "provided"), s(case, "expected"));
                assert_eq!(
                    compare_keys(&p, &e),
                    case["compare"].as_bool().unwrap(),
                    "{case}"
                );
                assert_eq!(
                    verify_api_key(&p, &e),
                    case["verify"].as_bool().unwrap(),
                    "{case}"
                );
            }
            _ => {
                let subs: Vec<String> = case["sub_keys"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|k| k.as_str().unwrap().to_string())
                    .collect();
                let got = verify_any_api_key(
                    &s(case, "provided"),
                    case["main"].as_str(),
                    subs.iter().map(String::as_str),
                );
                assert_eq!(got, case["result"].as_bool().unwrap(), "{case}");
            }
        }
    }
}
