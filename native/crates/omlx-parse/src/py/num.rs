// SPDX-License-Identifier: Apache-2.0
//! Python `int()`, `float()` and `repr(float)`.

use super::value::PyInt;
use super::{PyErr, PyErrKind};

const MAX_INT_DIGITS: usize = 4300;

// First code point (digit zero) of every run of ten Unicode `Nd` digits (Unicode 15.0).
const ND_ZEROS: [u32; 68] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66,
    0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90,
    0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
    0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650,
    0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16A60, 0x16AC0,
    0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E950,
    0x1FBF0,
];

/// The value of a Unicode decimal digit (`Nd`), as `int()` reads it.
pub fn decimal_digit(c: char) -> Option<u8> {
    let cp = u32::from(c);
    let idx = ND_ZEROS.partition_point(|&z| z <= cp).checked_sub(1)?;
    let offset = cp - ND_ZEROS[idx];
    (offset < 10).then_some(offset as u8)
}

/// `repr(x)` for a finite float.
pub fn float_repr(x: f64) -> String {
    let sci = format!("{x:e}");
    let (mantissa, _) = sci.split_once('e').unwrap_or((&sci, "0"));
    let ndigits = mantissa.chars().filter(char::is_ascii_digit).count();
    let sci = format!("{:.*e}", ndigits.saturating_sub(1), x);
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let point = exp + 1;
        let body = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else if point as usize >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(point as usize - digits.len()))
        } else {
            let (a, b) = digits.split_at(point as usize);
            format!("{a}.{b}")
        };
        format!("{sign}{body}")
    } else {
        let (first, rest) = digits.split_at(1);
        let frac = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{first}{frac}e{esign}{:02}", exp.abs())
    }
}

fn value_error(what: &str, s: &str) -> PyErr {
    PyErr::new(
        PyErrKind::ValueError,
        format!("invalid literal for {what}: {s:?}"),
    )
}

// Maps Nd digits to ASCII and removes single underscores between digits.
fn ascii_digits(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut prev_digit = false;
    let mut pending_underscore = false;
    for c in s.chars() {
        if c == '_' {
            if !prev_digit || pending_underscore {
                return None;
            }
            pending_underscore = true;
            continue;
        }
        let digit = decimal_digit(c);
        if pending_underscore && digit.is_none() {
            return None;
        }
        pending_underscore = false;
        match digit {
            Some(d) => {
                out.push(char::from(b'0' + d));
                prev_digit = true;
            }
            None => {
                out.push(c);
                prev_digit = false;
            }
        }
    }
    (!pending_underscore).then_some(out)
}

/// `int(s)` for a `str` argument.
pub fn parse_int(s: &str) -> Result<PyInt, PyErr> {
    let err = || value_error("int() with base 10", s);
    let body = s.trim_matches(char::is_whitespace);
    let (neg, rest) = match body.chars().next() {
        Some('-') => (true, &body[1..]),
        Some('+') => (false, &body[1..]),
        _ => (false, body),
    };
    let ascii = ascii_digits(rest).ok_or_else(err)?;
    if ascii.is_empty() || !ascii.bytes().all(|b| b.is_ascii_digit()) {
        return Err(err());
    }
    if ascii.len() > MAX_INT_DIGITS {
        return Err(PyErr::new(
            PyErrKind::ValueError,
            "Exceeds the limit (4300 digits) for integer string conversion",
        ));
    }
    let text = if neg { format!("-{ascii}") } else { ascii };
    PyInt::from_decimal(&text).ok_or_else(err)
}

/// `float(s)` for a `str` argument.
pub fn parse_float(s: &str) -> Result<f64, PyErr> {
    let err = || value_error("float()", s);
    let body = s.trim_matches(char::is_whitespace);
    let (neg, rest) = match body.chars().next() {
        Some('-') => (true, &body[1..]),
        Some('+') => (false, &body[1..]),
        _ => (false, body),
    };
    let lower = rest.to_ascii_lowercase();
    let special = match lower.as_str() {
        "inf" | "infinity" => Some(f64::INFINITY),
        "nan" => Some(f64::NAN),
        _ => None,
    };
    if let Some(v) = special {
        return Ok(if neg { -v } else { v });
    }
    let ascii = ascii_digits(rest).ok_or_else(err)?;
    if !is_decimal_literal(&ascii) {
        return Err(err());
    }
    let v: f64 = ascii.parse().map_err(|_| err())?;
    Ok(if neg { -v } else { v })
}

fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut mantissa_digits = i - int_start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        mantissa_digits += i - frac_start;
    }
    if mantissa_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == b.len()
}
