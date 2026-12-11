// SPDX-License-Identifier: Apache-2.0
use omlx_auth::{SessionError, SessionSigner, b64};

#[test]
fn oversized_timestamp_is_bad_signature_not_overflow() {
    let signer = SessionSigner::new("k");
    let payload = b64::encode(br#"{"admin":true,"remember":false}"#);
    let ts = b64::encode(&[1u8; 9]);
    let token = signer.sign_value(&format!("{payload}.{ts}"));
    assert_eq!(
        signer.loads(&token, Some(10), 0),
        Err(SessionError::BadSignature("timestamp"))
    );
    assert!(!signer.verify_session_token(&token, 86_400, u64::MAX));
}

#[test]
fn future_and_max_timestamps_are_expired() {
    let signer = SessionSigner::new("k");
    let token = signer.create_session_token(false, u64::MAX);
    assert_eq!(
        signer.verify(&token, 86_400, 0),
        Err(SessionError::Expired {
            age: i64::MIN,
            max_age: 86_400
        })
    );
    let token = signer.create_session_token(false, 101);
    assert_eq!(
        signer.verify(&token, 86_400, 100),
        Err(SessionError::Expired {
            age: -1,
            max_age: 86_400
        })
    );
}

#[test]
fn known_python_tokens() {
    let signer = SessionSigner::new("k");
    assert_eq!(
        signer.create_session_token(false, 1),
        "eyJhZG1pbiI6dHJ1ZSwicmVtZW1iZXIiOmZhbHNlfQ.AQ.py-m9D-HVW9e44M8TnQQfWbeXZA"
    );
    assert_eq!(
        signer.create_session_token(true, 1),
        "eyJhZG1pbiI6dHJ1ZSwicmVtZW1iZXIiOnRydWV9.AQ.lb10rvPFVfSddgeBsoaI_ngpqRU"
    );
}
