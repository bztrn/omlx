// SPDX-License-Identifier: Apache-2.0
//! API key checks from `omlx/admin/auth.py`.

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

/// Non-ASCII code points for which Python 3.12 `str.isprintable` is false
/// (Unicode 15.0 categories Cc, Cf, Co, Zl, Zp, Zs; unassigned ones excluded).
const NOT_PRINTABLE: [(u32, u32); 27] = [
    (0x80, 0xa0),
    (0xad, 0xad),
    (0x600, 0x605),
    (0x61c, 0x61c),
    (0x6dd, 0x6dd),
    (0x70f, 0x70f),
    (0x890, 0x891),
    (0x8e2, 0x8e2),
    (0x1680, 0x1680),
    (0x180e, 0x180e),
    (0x2000, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x2064),
    (0x2066, 0x206f),
    (0x3000, 0x3000),
    (0xe000, 0xf8ff),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x1343f),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0001, 0xe0001),
    (0xe0020, 0xe007f),
    (0xf0000, 0xffffd),
    (0x100000, 0x10fffd),
];

fn py_isspace(c: char) -> bool {
    matches!(
        c as u32,
        0x09..=0x0d | 0x1c..=0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000
    )
}

fn py_isprintable(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x80 {
        return (0x20..0x7f).contains(&cp);
    }
    !NOT_PRINTABLE
        .iter()
        .any(|(lo, hi)| (*lo..=*hi).contains(&cp))
}

/// Constant-time comparison of the UTF-8 bytes of two keys.
pub fn compare_keys(provided: &str, expected: &str) -> bool {
    provided.len() == expected.len() && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

/// `verify_api_key`: false when either key is empty.
pub fn verify_api_key(provided: &str, server_key: &str) -> bool {
    !provided.is_empty() && !server_key.is_empty() && compare_keys(provided, server_key)
}

/// `verify_any_api_key`: the main key, then every non-empty sub key.
pub fn verify_any_api_key<'a>(
    provided: &str,
    main_key: Option<&str>,
    sub_keys: impl IntoIterator<Item = &'a str>,
) -> bool {
    if provided.is_empty() {
        return false;
    }
    if main_key.is_some_and(|k| !k.is_empty() && compare_keys(provided, k)) {
        return true;
    }
    sub_keys
        .into_iter()
        .any(|k| !k.is_empty() && compare_keys(provided, k))
}

/// First 8 hex digits of the SHA-256 of the key.
pub fn fingerprint_key(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `validate_api_key`: `Err` carries Python's message.
pub fn validate_api_key(key: &str) -> Result<(), &'static str> {
    if key.chars().count() < 4 {
        return Err("API key must be at least 4 characters");
    }
    if key.chars().any(py_isspace) {
        return Err("API key must not contain whitespace");
    }
    if !key.chars().all(py_isprintable) {
        return Err("API key must contain only printable characters");
    }
    if !key.is_ascii() {
        return Err("API key must contain only ASCII characters");
    }
    Ok(())
}
