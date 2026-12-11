// SPDX-License-Identifier: Apache-2.0
//! Admin session tokens compatible with `itsdangerous.URLSafeTimedSerializer`
//! as `omlx/admin/auth.py` uses it.

use hmac::{Hmac, KeyInit, Mac};
use sha1::{Digest, Sha1};
use subtle::ConstantTimeEq as _;

use crate::b64;

/// Name of the admin session cookie.
pub const SESSION_COOKIE_NAME: &str = "omlx_admin_session";
/// Lifetime of a session token without "remember me", in seconds.
pub const SESSION_MAX_AGE: u64 = 86_400;
/// Lifetime of a "remember me" session token, in seconds.
pub const REMEMBER_ME_MAX_AGE: u64 = 2_592_000;

/// Why a token was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// The token is malformed or its signature does not match (`BadSignature`).
    #[error("bad signature: {0}")]
    BadSignature(&'static str),
    /// The signature matches but the token is older than allowed or from the future.
    #[error("signature age {age} > {max_age} seconds")]
    Expired { age: i64, max_age: u64 },
    /// The payload is valid JSON that `verify_session_token` cannot read.
    #[error("payload is not a JSON object")]
    Payload,
}

/// Signs and checks admin session tokens with one secret key.
#[derive(Clone)]
pub struct SessionSigner {
    key: [u8; 20],
}

impl std::fmt::Debug for SessionSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionSigner { .. }")
    }
}

impl SessionSigner {
    /// `URLSafeTimedSerializer(secret_key)`: the signing key is
    /// `sha1(b"itsdangerous" + b"signer" + secret)`.
    pub fn new(secret_key: &str) -> Self {
        let mut hasher = Sha1::new();
        hasher.update(b"itsdangerous");
        hasher.update(b"signer");
        hasher.update(secret_key.as_bytes());
        Self {
            key: hasher.finalize().into(),
        }
    }

    fn mac(&self, value: &[u8]) -> [u8; 20] {
        let mut block = [0u8; 64];
        block[..20].copy_from_slice(&self.key);
        let mut mac = <Hmac<Sha1> as KeyInit>::new(&block.into());
        mac.update(value);
        mac.finalize().into_bytes().into()
    }

    /// Signs `payload` (compact JSON) at `now` seconds since the epoch.
    pub fn sign(&self, payload: &str, now: u64) -> String {
        let ts = now.to_be_bytes();
        let first = ts.iter().position(|b| *b != 0).unwrap_or(ts.len());
        let mut value = b64::encode(payload.as_bytes());
        value.push('.');
        value.push_str(&b64::encode(&ts[first..]));
        self.sign_value(&value)
    }

    /// Appends `.` and the signature of `value`.
    pub fn sign_value(&self, value: &str) -> String {
        format!("{value}.{}", b64::encode(&self.mac(value.as_bytes())))
    }

    /// `create_session_token(remember)` at `now` seconds since the epoch.
    pub fn create_session_token(&self, remember: bool, now: u64) -> String {
        self.sign(&format!("{{\"admin\":true,\"remember\":{remember}}}"), now)
    }

    /// `URLSafeTimedSerializer.loads(token, max_age)` at `now`; returns the payload.
    pub fn loads(
        &self,
        token: &str,
        max_age: Option<u64>,
        now: u64,
    ) -> Result<serde_json::Value, SessionError> {
        let (value, signature) = token
            .rsplit_once('.')
            .ok_or(SessionError::BadSignature("no separator"))?;
        let signature =
            b64::decode(signature).ok_or(SessionError::BadSignature("signature encoding"))?;
        if !bool::from(self.mac(value.as_bytes()).ct_eq(signature.as_slice())) {
            return Err(SessionError::BadSignature("signature mismatch"));
        }
        let (payload, ts) = value
            .rsplit_once('.')
            .ok_or(SessionError::BadSignature("timestamp missing"))?;
        let ts = b64::decode(ts)
            .filter(|b| b.len() <= 8)
            .ok_or(SessionError::BadSignature("timestamp"))?;
        let ts = ts.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
        if let Some(max_age) = max_age {
            let age = i128::from(now) - i128::from(ts);
            if age > i128::from(max_age) || age < 0 {
                let age = i64::try_from(age).unwrap_or(i64::MIN);
                return Err(SessionError::Expired { age, max_age });
            }
        }
        if payload.starts_with('.') {
            return Err(SessionError::BadSignature("compressed payload"));
        }
        let bytes = b64::decode(payload).ok_or(SessionError::BadSignature("payload encoding"))?;
        serde_json::from_slice(&bytes).map_err(|_| SessionError::BadSignature("payload json"))
    }

    /// `verify_session_token(token, max_age)` at `now`. A "remember me" token
    /// is held to `REMEMBER_ME_MAX_AGE` whatever `max_age` is.
    pub fn verify(&self, token: &str, max_age: u64, now: u64) -> Result<(), SessionError> {
        let data = self.loads(token, None, now)?;
        let object = data.as_object().ok_or(SessionError::Payload)?;
        if object.get("admin") != Some(&serde_json::Value::Bool(true)) {
            return Err(SessionError::BadSignature("not an admin session"));
        }
        let max_age = if object.get("remember").is_some_and(truthy) {
            REMEMBER_ME_MAX_AGE
        } else {
            max_age
        };
        self.loads(token, Some(max_age), now).map(drop)
    }

    /// `verify` as a bool.
    pub fn verify_session_token(&self, token: &str, max_age: u64, now: u64) -> bool {
        self.verify(token, max_age, now).is_ok()
    }
}

fn truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}
