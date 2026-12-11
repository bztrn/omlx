// SPDX-License-Identifier: Apache-2.0
//! The URL-safe base64 of `itsdangerous.encoding`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// `itsdangerous.encoding.base64_encode`: URL-safe alphabet, no padding.
pub fn encode(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

fn sextet(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

/// `itsdangerous.encoding.base64_decode`, which pads the text and hands it to
/// CPython's non-strict `a2b_base64`: non-ASCII characters are dropped,
/// other characters outside the alphabet are skipped, and `=` ends the data
/// once it completes a group. `None` where Python raises `BadData`.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = text.bytes().filter(u8::is_ascii).collect();
    bytes.resize(bytes.len() + (4 - bytes.len() % 4) % 4, b'=');
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let (mut quad, mut left, mut pads) = (0u8, 0u8, 0u8);
    for c in bytes {
        if c == b'=' {
            if quad >= 2 {
                pads += 1;
                if quad + pads >= 4 {
                    return Some(out);
                }
            }
            continue;
        }
        let Some(v) = sextet(c) else { continue };
        pads = 0;
        match quad {
            0 => {
                quad = 1;
                left = v;
            }
            1 => {
                quad = 2;
                out.push((left << 2) | (v >> 4));
                left = v & 0x0f;
            }
            2 => {
                quad = 3;
                out.push((left << 4) | (v >> 2));
                left = v & 0x03;
            }
            _ => {
                quad = 0;
                out.push((left << 6) | v);
                left = 0;
            }
        }
    }
    (quad == 0).then_some(out)
}
