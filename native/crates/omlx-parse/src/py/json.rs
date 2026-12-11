// SPDX-License-Identifier: Apache-2.0
//! Python `json` module semantics: `loads`, `JSONDecoder.raw_decode` and `dumps`.

use super::num::{float_repr, parse_float, parse_int};
use super::{PyDict, PyErr, PyErrKind, PyValue};

/// Deepest array or object nesting Python 3.12 decodes from a shallow stack.
pub const MAX_DEPTH: usize = 9997;

fn decode_error(msg: &str, pos: usize) -> PyErr {
    PyErr::new(PyErrKind::ValueError, format!("{msg}: char {pos}"))
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_ws(s[i]) {
        i += 1;
    }
    i
}

/// `json.loads(s, strict=strict)`.
pub fn loads(s: &str, strict: bool) -> Result<PyValue, PyErr> {
    if s.starts_with('\u{feff}') {
        return Err(decode_error(
            "Unexpected UTF-8 BOM (decode using utf-8-sig)",
            0,
        ));
    }
    let start = skip_ws(s.as_bytes(), 0);
    let (value, end) = decode_at(s, start, strict)?;
    let end = skip_ws(s.as_bytes(), end);
    if end != s.len() {
        return Err(decode_error("Extra data", end));
    }
    Ok(value)
}

/// `json.JSONDecoder(strict=strict).raw_decode(s, start)` with byte offsets.
pub fn raw_decode(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    decode_at(s, start, strict)
}

enum Frame {
    List(Vec<PyValue>),
    Dict(PyDict, PyValue),
}

fn decode_at(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    let mut stack: Vec<Frame> = Vec::new();
    let mut i = start;
    loop {
        // Parse one value at i, or open a container.
        let mut value = match b.get(i) {
            Some(b'[') => {
                if stack.len() >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded while decoding a JSON array from a unicode string",
                    ));
                }
                i = skip_ws(b, i + 1);
                if b.get(i) == Some(&b']') {
                    i += 1;
                    Some(PyValue::List(Vec::new()))
                } else {
                    stack.push(Frame::List(Vec::new()));
                    None
                }
            }
            Some(b'{') => {
                if stack.len() >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded while decoding a JSON object from a unicode string",
                    ));
                }
                i = skip_ws(b, i + 1);
                if b.get(i) == Some(&b'}') {
                    i += 1;
                    Some(PyValue::Dict(PyDict::new()))
                } else {
                    let (key, next) = object_key(s, i, strict)?;
                    i = next;
                    stack.push(Frame::Dict(PyDict::new(), key));
                    None
                }
            }
            _ => {
                let (v, next) = scalar(s, i, strict)?;
                i = next;
                Some(v)
            }
        };
        // Close containers while a value is complete.
        while let Some(v) = value.take() {
            match stack.last_mut() {
                None => return Ok((v, i)),
                Some(Frame::List(items)) => {
                    items.push(v);
                    i = skip_ws(b, i);
                    match b.get(i) {
                        Some(b',') => i = skip_ws(b, i + 1),
                        Some(b']') => {
                            i += 1;
                            if let Some(Frame::List(items)) = stack.pop() {
                                value = Some(PyValue::List(items));
                            }
                        }
                        _ => return Err(decode_error("Expecting ',' delimiter", i)),
                    }
                }
                Some(Frame::Dict(dict, key)) => {
                    let key = std::mem::replace(key, PyValue::None);
                    dict.insert(key, v)?;
                    i = skip_ws(b, i);
                    match b.get(i) {
                        Some(b',') => {
                            i = skip_ws(b, i + 1);
                            let (k, next) = object_key(s, i, strict)?;
                            i = next;
                            if let Some(Frame::Dict(_, slot)) = stack.last_mut() {
                                *slot = k;
                            }
                        }
                        Some(b'}') => {
                            i += 1;
                            if let Some(Frame::Dict(dict, _)) = stack.pop() {
                                value = Some(PyValue::Dict(dict));
                            }
                        }
                        _ => return Err(decode_error("Expecting ',' delimiter", i)),
                    }
                }
            }
        }
    }
}

// Reads `"key" :` and leaves the index at the value (after whitespace).
fn object_key(s: &str, i: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    if b.get(i) != Some(&b'"') {
        return Err(decode_error(
            "Expecting property name enclosed in double quotes",
            i,
        ));
    }
    let (key, next) = string(s, i + 1, strict)?;
    let mut j = skip_ws(b, next);
    if b.get(j) != Some(&b':') {
        return Err(decode_error("Expecting ':' delimiter", j));
    }
    j = skip_ws(b, j + 1);
    Ok((PyValue::Str(key), j))
}

fn scalar(s: &str, i: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    let rest = &s[i.min(s.len())..];
    let word = |w: &str, v: PyValue| rest.starts_with(w).then(|| (v, i + w.len()));
    let found = match b.get(i) {
        Some(b'"') => {
            let (text, next) = string(s, i + 1, strict)?;
            return Ok((PyValue::Str(text), next));
        }
        Some(b'n') => word("null", PyValue::None),
        Some(b't') => word("true", PyValue::Bool(true)),
        Some(b'f') => word("false", PyValue::Bool(false)),
        Some(b'N') => word("NaN", PyValue::Float(f64::NAN)),
        Some(b'I') => word("Infinity", PyValue::Float(f64::INFINITY)),
        Some(b'-') if rest.starts_with("-Infinity") => {
            Some((PyValue::Float(f64::NEG_INFINITY), i + 9))
        }
        Some(c) if *c == b'-' || c.is_ascii_digit() => number(s, i)?,
        _ => None,
    };
    found.ok_or_else(|| decode_error("Expecting value", i))
}

fn number(s: &str, start: usize) -> Result<Option<(PyValue, usize)>, PyErr> {
    let b = s.as_bytes();
    let mut i = start;
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(c) if c.is_ascii_digit() => {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        _ => return Ok(None),
    }
    let mut is_float = false;
    if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        is_float = true;
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            is_float = true;
            i = j;
        }
    }
    let text = &s[start..i];
    let value = if is_float {
        PyValue::Float(parse_float(text)?)
    } else {
        PyValue::Int(parse_int(text)?)
    };
    Ok(Some((value, i)))
}

fn hex4(s: &str, i: usize) -> Option<u32> {
    let h = s.get(i..i + 4)?;
    if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

// Decodes a string body starting after the opening quote.
fn string(s: &str, start: usize, strict: bool) -> Result<(String, usize), PyErr> {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = start;
    loop {
        let run = i;
        while i < b.len() && b[i] != b'"' && b[i] != b'\\' && (!strict || b[i] >= 0x20) {
            i += 1;
        }
        out.push_str(&s[run..i]);
        match b.get(i) {
            None => {
                return Err(decode_error(
                    "Unterminated string starting at",
                    start.saturating_sub(1),
                ));
            }
            Some(b'"') => return Ok((out, i + 1)),
            Some(b'\\') => {
                let esc = b.get(i + 1).copied();
                i += 2;
                let c = match esc {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'/') => '/',
                    Some(b'b') => '\u{8}',
                    Some(b'f') => '\u{c}',
                    Some(b'n') => '\n',
                    Some(b'r') => '\r',
                    Some(b't') => '\t',
                    Some(b'u') => {
                        let hi = hex4(s, i)
                            .ok_or_else(|| decode_error("Invalid \\uXXXX escape", i - 1))?;
                        i += 4;
                        let mut cp = hi;
                        if (0xD800..0xDC00).contains(&hi)
                            && s.get(i..i + 2) == Some("\\u")
                            && let Some(lo) = hex4(s, i + 2)
                            && (0xDC00..0xE000).contains(&lo)
                        {
                            cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                            i += 6;
                        }
                        char::from_u32(cp).unwrap_or('\u{fffd}')
                    }
                    _ => return Err(decode_error("Invalid \\escape", i - 2)),
                };
                out.push(c);
            }
            Some(_) => return Err(decode_error("Invalid control character at", i)),
        }
    }
}

/// `json.dumps(v, ensure_ascii=False)`.
pub fn dumps(v: &PyValue) -> Result<String, PyErr> {
    enum Item<'a> {
        Value(&'a PyValue, usize),
        Raw(std::borrow::Cow<'static, str>),
    }
    let mut out = String::new();
    let mut stack = vec![Item::Value(v, 0)];
    while let Some(item) = stack.pop() {
        let (v, depth) = match item {
            Item::Raw(text) => {
                out.push_str(&text);
                continue;
            }
            Item::Value(v, depth) => (v, depth),
        };
        match v {
            PyValue::List(items) | PyValue::Tuple(items) => {
                if depth >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded",
                    ));
                }
                out.push('[');
                stack.push(Item::Raw("]".into()));
                for (n, x) in items.iter().enumerate().rev() {
                    stack.push(Item::Value(x, depth + 1));
                    if n > 0 {
                        stack.push(Item::Raw(", ".into()));
                    }
                }
            }
            PyValue::Dict(dict) => {
                if depth >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded",
                    ));
                }
                out.push('{');
                let mut parts = Vec::with_capacity(dict.len());
                for (k, x) in dict.iter() {
                    parts.push((key_text(k)?, x));
                }
                stack.push(Item::Raw("}".into()));
                let mut pending: Vec<Item> = Vec::new();
                for (n, (key, x)) in parts.into_iter().enumerate() {
                    if n > 0 {
                        pending.push(Item::Raw(", ".into()));
                    }
                    let mut quoted = String::new();
                    push_quoted(&mut quoted, &key);
                    quoted.push_str(": ");
                    pending.push(Item::Raw(quoted.into()));
                    pending.push(Item::Value(x, depth + 1));
                }
                stack.extend(pending.into_iter().rev());
            }
            scalar => out.push_str(&scalar_text(scalar)?),
        }
    }
    Ok(out)
}

fn float_text(x: f64) -> String {
    if x.is_nan() {
        "NaN".to_string()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        float_repr(x)
    }
}

fn scalar_text(v: &PyValue) -> Result<String, PyErr> {
    Ok(match v {
        PyValue::None => "null".to_string(),
        PyValue::Bool(true) => "true".to_string(),
        PyValue::Bool(false) => "false".to_string(),
        PyValue::Int(i) => i.as_str().to_string(),
        PyValue::Float(x) => float_text(*x),
        PyValue::Str(s) => {
            let mut out = String::new();
            push_quoted(&mut out, s);
            out
        }
        PyValue::Opaque(name) => {
            return Err(PyErr::new(
                PyErrKind::TypeError,
                format!("Object of type {name} is not JSON serializable"),
            ));
        }
        PyValue::List(_) | PyValue::Tuple(_) | PyValue::Dict(_) => String::new(),
    })
}

fn key_text(k: &PyValue) -> Result<String, PyErr> {
    Ok(match k {
        PyValue::Str(s) => s.clone(),
        PyValue::Int(i) => i.as_str().to_string(),
        PyValue::Float(x) => float_text(*x),
        PyValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        PyValue::None => "null".to_string(),
        other => {
            let name = match other {
                PyValue::Opaque(n) => n.as_str(),
                o => o.type_name(),
            };
            return Err(PyErr::new(
                PyErrKind::TypeError,
                format!("keys must be str, int, float, bool or None, not {name}"),
            ));
        }
    })
}

fn push_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
