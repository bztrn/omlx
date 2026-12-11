// SPDX-License-Identifier: Apache-2.0
//! Python conversions (`float()`, `int()`, `parse_size`) on JSON values.

use crate::pyjson::Value;

fn strip_underscores(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'_' {
            let before = i.checked_sub(1).and_then(|j| bytes.get(j));
            let after = bytes.get(i + 1);
            if !before.is_some_and(u8::is_ascii_digit) || !after.is_some_and(u8::is_ascii_digit) {
                return None;
            }
        }
    }
    Some(text.replace('_', ""))
}

/// `float(text)` for a Python `str`; `None` where Python raises ValueError.
pub fn parse_py_float(text: &str) -> Option<f64> {
    strip_underscores(text.trim())?.parse::<f64>().ok()
}

/// `int(text)` for a Python `str`; `None` where Python raises ValueError.
pub fn parse_py_int(text: &str) -> Option<i128> {
    let cleaned = strip_underscores(text.trim())?;
    let digits = cleaned.strip_prefix(['+', '-']).unwrap_or(&cleaned);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    cleaned.parse::<i128>().ok()
}

/// Python `float(value)`; the error is the message Python's exception carries.
pub fn py_float(value: &Value) -> Result<f64, String> {
    match value {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        Value::Str(s) => parse_py_float(s)
            .ok_or_else(|| format!("could not convert string to float: {}", value.py_repr())),
        other => Err(format!(
            "float() argument must be a string or a real number, not '{}'",
            other.type_name()
        )),
    }
}

/// Python `int(value)`; the error is the message Python's exception carries.
pub fn py_int(value: &Value) -> Result<i128, String> {
    match value {
        Value::Bool(b) => Ok(i128::from(*b)),
        Value::Int(i) => Ok(*i),
        Value::Float(f) if f.is_finite() => Ok(f.trunc() as i128),
        Value::Float(f) if f.is_nan() => Err("cannot convert float NaN to integer".into()),
        Value::Float(_) => Err("cannot convert float infinity to integer".into()),
        Value::Str(s) => parse_py_int(s).ok_or_else(|| {
            format!(
                "invalid literal for int() with base 10: {}",
                value.py_repr()
            )
        }),
        other => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            other.type_name()
        )),
    }
}

const SIZE_UNITS: [(&str, f64); 5] = [
    ("B", 1.0),
    ("KB", 1024.0),
    ("MB", 1_048_576.0),
    ("GB", 1_073_741_824.0),
    ("TB", 1_099_511_627_776.0),
];

/// `omlx.config.parse_size`; the error is the message of the exception Python raises.
pub fn parse_size(value: &Value) -> Result<i128, String> {
    let Value::Str(text) = value else {
        return Err(format!(
            "'{}' object has no attribute 'strip'",
            value.type_name()
        ));
    };
    let size = text.trim().to_uppercase();
    for (unit, multiplier) in SIZE_UNITS {
        if let Some(number) = size.strip_suffix(unit)
            && let Some(parsed) = parse_py_float(number)
        {
            let bytes = parsed * multiplier;
            if bytes.is_finite() {
                return Ok(bytes.trunc() as i128);
            }
        }
    }
    parse_py_int(&size).ok_or_else(|| format!("Invalid size string: {size}"))
}
