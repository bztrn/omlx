// SPDX-License-Identifier: Apache-2.0
//! Argument serialization, tool-call building and schema-aware parameter coercion.

use super::ToolCall;
use crate::py::expr::literal_eval;
use crate::py::json::{dumps, loads, raw_decode};
use crate::py::num::{parse_float, parse_int};
use crate::py::text::{char_len, is_space, py_strip};
use crate::py::{PyDict, PyErr, PyErrKind, PyInt, PyValue};

const STRING_TYPES: [&str; 6] = ["string", "str", "text", "varchar", "char", "enum"];
const BOOL_TYPES: [&str; 3] = ["boolean", "bool", "binary"];
const CONTAINER_TYPES: [&str; 3] = ["object", "array", "arr"];
const INT_PREFIXES: [&str; 5] = ["int", "uint", "long", "short", "unsigned"];
static NONE: PyValue = PyValue::None;
const ARRAY_NAMES: [&str; 3] = ["array", "arr", "list"];

/// Serializes parser output to a JSON-object arguments string; non-objects become `"{}"`.
pub fn serialize_tool_call_arguments(arguments: &PyValue) -> Result<String, PyErr> {
    match arguments {
        PyValue::Dict(_) => dumps(arguments),
        PyValue::Str(s) => match loads(s, true) {
            Ok(parsed @ PyValue::Dict(_)) => dumps(&parsed),
            Ok(_) => Ok("{}".to_string()),
            Err(e) if e.kind == PyErrKind::ValueError => Ok("{}".to_string()),
            Err(e) => Err(e),
        },
        _ => Ok("{}".to_string()),
    }
}

/// A tool call with serialized arguments, or `None` when they cannot be serialized.
/// The name is stripped, as the `FunctionCall` validator does.
pub fn build_tool_call(name: &str, arguments: &PyValue) -> Option<ToolCall> {
    serialize_tool_call_arguments(arguments)
        .ok()
        .map(|arguments| ToolCall {
            name: py_strip(name).to_string(),
            arguments,
        })
}

/// The declared parameter `properties` of the tool named `func_name`, or an empty dict.
pub fn tool_param_properties(func_name: &str, tools: Option<&PyValue>) -> PyDict {
    let Some(PyValue::List(items) | PyValue::Tuple(items)) = tools else {
        return PyDict::new();
    };
    for tool in items {
        let Some(PyValue::Dict(func)) = tool.as_dict().and_then(|t| t.get_str("function")) else {
            continue;
        };
        if func.get_str("name").and_then(PyValue::as_str) != Some(func_name) {
            continue;
        }
        if let Some(PyValue::Dict(params)) = func.get_str("parameters")
            && let Some(PyValue::Dict(props)) = params.get_str("properties")
        {
            return props.clone();
        }
        return PyDict::new();
    }
    PyDict::new()
}

/// Whether a declared parameter type is a container (array or object).
pub fn is_container_type(ptype: &str) -> bool {
    CONTAINER_TYPES.contains(&ptype) || ptype.starts_with("dict") || ptype.starts_with("list")
}

fn is_type(value: &PyValue, name: &str) -> Option<bool> {
    Some(match name {
        "array" => matches!(value, PyValue::List(_) | PyValue::Tuple(_)),
        "boolean" => matches!(value, PyValue::Bool(_)),
        "integer" => match value {
            PyValue::Int(_) => true,
            PyValue::Float(x) => x.is_finite() && x.fract() == 0.0,
            _ => false,
        },
        "null" => matches!(value, PyValue::None),
        "number" => matches!(value, PyValue::Int(_) | PyValue::Float(_)),
        "object" => matches!(value, PyValue::Dict(_)),
        "string" => matches!(value, PyValue::Str(_)),
        _ => return None,
    })
}

/// jsonschema Draft 2020-12 type check against alternatives; `None` for a malformed list.
pub fn matches_union_type(value: &PyValue, types: &[PyValue]) -> Option<bool> {
    if types.is_empty() {
        return None;
    }
    for ptype in types {
        if is_type(value, ptype.as_str()?)? {
            return Some(true);
        }
    }
    Some(false)
}

fn union_admits_boolean(types: Option<&[PyValue]>) -> bool {
    types.is_some_and(|types| {
        types
            .iter()
            .any(|t| t.as_str().is_some_and(|t| BOOL_TYPES.contains(&t)))
    })
}

/// `_union_keyword_types`: the `type` of every `oneOf`/`anyOf` alternative, or `None` when
/// there are none or one has no string type.
pub fn union_keyword_types(spec: &PyDict) -> Option<Vec<PyValue>> {
    let mut alts = Vec::new();
    for group in ["oneOf", "anyOf"] {
        if let Some(PyValue::List(items)) = spec.get_str(group) {
            alts.extend(items);
        }
    }
    if alts.is_empty() {
        return None;
    }
    alts.into_iter()
        .map(|alt| match alt.as_dict().and_then(|a| a.get_str("type")) {
            Some(t @ PyValue::Str(_)) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn names_array(v: Option<&PyValue>) -> bool {
    v.and_then(PyValue::as_str)
        .is_some_and(|t| ARRAY_NAMES.contains(&py_strip(t).to_lowercase().as_str()))
}

fn merge_json_fragments(val: &str, spec: &PyValue) -> Option<Vec<PyValue>> {
    let spec = spec.as_dict()?;
    if !names_array(spec.get_str("type")) {
        return None;
    }
    let mut fragments = Vec::new();
    let mut pos = 0;
    loop {
        pos += val[pos..].len() - val[pos..].trim_start_matches(is_space).len();
        if pos >= val.len() {
            break;
        }
        let (obj, end) = raw_decode(val, pos, false).ok()?;
        fragments.push(obj);
        pos = end;
    }
    if fragments.len() < 2 {
        return None;
    }
    let items_are_arrays = names_array(
        spec.get_str("items")
            .and_then(PyValue::as_dict)
            .and_then(|items| items.get_str("type")),
    );
    if fragments.iter().all(|f| matches!(f, PyValue::List(_))) {
        if items_are_arrays {
            return Some(fragments);
        }
        return Some(
            fragments
                .into_iter()
                .flat_map(|mut f| match &mut f {
                    PyValue::List(items) => std::mem::take(items),
                    _ => Vec::new(),
                })
                .collect(),
        );
    }
    let scalar = |f: &PyValue| !matches!(f, PyValue::List(_) | PyValue::Dict(_));
    if fragments.iter().all(scalar) || fragments.iter().all(|f| matches!(f, PyValue::Dict(_))) {
        return Some(fragments);
    }
    None
}

/// Merged fragments, or `value` when merging gives nothing or an empty list.
fn merge_or(text: &str, spec: &PyValue, value: PyValue) -> PyValue {
    match merge_json_fragments(text, spec) {
        Some(merged) if !merged.is_empty() => PyValue::List(merged),
        _ => value,
    }
}

/// Best-effort repair of near-valid JSON with unbalanced brackets; `None` when it still fails.
pub fn repair_json_value(val: &str) -> Option<PyValue> {
    let mut out = String::with_capacity(val.len() + 8);
    let mut stack: Vec<char> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in val.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            '[' => {
                stack.push(']');
                out.push(ch);
            }
            '{' => {
                stack.push('}');
                out.push(ch);
            }
            ']' | '}' => {
                if let Some(closer) = stack.pop() {
                    out.push(closer);
                }
            }
            _ => out.push(ch),
        }
    }
    if in_string {
        out.push('"');
    }
    out.extend(stack.into_iter().rev());
    loads(&out, false).ok()
}

/// `int(x)` for a finite float with no fractional part.
fn integral_float_to_int(x: f64) -> PyInt {
    const BASE: u64 = 1_000_000_000;
    if x.abs() < 9_223_372_036_854_775_808.0 {
        return PyInt::from_i64(x as i64);
    }
    // |x| >= 2**63, so x is a 53-bit mantissa times 2**exp with exp >= 11.
    let bits = x.abs().to_bits();
    let exp = ((bits >> 52) & 0x7ff) - 1075;
    let mut mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    let mut limbs: Vec<u64> = Vec::new();
    while mantissa > 0 {
        limbs.push(mantissa % BASE);
        mantissa /= BASE;
    }
    for _ in 0..exp {
        let mut carry = 0;
        for limb in limbs.iter_mut() {
            let v = *limb * 2 + carry;
            *limb = v % BASE;
            carry = v / BASE;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut text = String::new();
    if x < 0.0 {
        text.push('-');
    }
    let mut rev = limbs.iter().rev();
    if let Some(top) = rev.next() {
        text.push_str(&top.to_string());
    }
    for limb in rev {
        text.push_str(&format!("{limb:09}"));
    }
    PyInt::from_decimal(&text).unwrap_or_else(|| PyInt::from_i64(0))
}

/// Converts an extracted parameter value per its declared schema type, like the Python helper.
pub fn coerce_param_value(val: &str, key: &str, props: &PyDict, _func_name: &str) -> PyValue {
    let raw = || PyValue::Str(val.to_string());
    let spec = props.get_str(key);
    let spec_dict = spec.and_then(PyValue::as_dict);
    let raw_type = spec_dict.and_then(|s| s.get_str("type"));
    let Some(PyValue::Str(raw_type)) = raw_type else {
        let types: Option<Vec<PyValue>> = match (raw_type, spec_dict) {
            (Some(PyValue::List(items)), _) => Some(items.clone()),
            (_, Some(spec)) => union_keyword_types(spec),
            _ => None,
        };
        let stripped = py_strip(val);
        if char_len(stripped) <= 5 && union_admits_boolean(types.as_deref()) {
            let lowered = stripped.to_lowercase();
            if lowered == "true" || lowered == "false" {
                return PyValue::Bool(lowered == "true");
            }
        }
        let Ok(decoded) = loads(val, true) else {
            return raw();
        };
        if let Some(types) = types {
            return match matches_union_type(&decoded, &types) {
                Some(false) => raw(),
                _ => decoded,
            };
        }
        return decoded;
    };
    let spec = spec.unwrap_or(&NONE);
    if py_strip(val).to_lowercase() == "null" {
        return PyValue::None;
    }
    let ptype = py_strip(raw_type).to_lowercase();
    if STRING_TYPES.contains(&ptype.as_str()) {
        let stripped = py_strip(val);
        if char_len(stripped) >= 2
            && stripped.starts_with('"')
            && stripped.ends_with('"')
            && let Ok(decoded @ PyValue::Str(_)) = loads(stripped, true)
        {
            return decoded;
        }
        return raw();
    }
    if BOOL_TYPES.contains(&ptype.as_str()) {
        let lowered = py_strip(val).to_lowercase();
        if lowered == "true" || lowered == "false" {
            return PyValue::Bool(lowered == "true");
        }
    }
    if INT_PREFIXES.iter().any(|p| ptype.starts_with(p)) {
        if let Ok(i) = parse_int(py_strip(val)) {
            return PyValue::Int(i);
        }
    } else if (ptype.starts_with("num") || ptype.starts_with("float"))
        && let Ok(num) = parse_float(py_strip(val))
    {
        if num.is_finite() && num.fract() == 0.0 {
            return PyValue::Int(integral_float_to_int(num));
        }
        if num.is_finite() {
            return PyValue::Float(num);
        }
    }
    let is_container = is_container_type(&ptype);
    if let Ok(decoded) = loads(val, false) {
        return match &decoded {
            PyValue::Str(s) if is_container => merge_or(s, spec, PyValue::Str(s.clone())),
            _ => decoded,
        };
    }
    if let Ok(mut v) = literal_eval(val) {
        if let PyValue::Tuple(items) = &mut v {
            return PyValue::List(std::mem::take(items));
        }
        if matches!(v, PyValue::Dict(_) | PyValue::List(_)) {
            return v;
        }
    }
    if is_container {
        if let Some(merged) = merge_json_fragments(val, spec) {
            return PyValue::List(merged);
        }
        // A repaired JSON `null` is indistinguishable from failure in Python.
        if let Some(repaired) = repair_json_value(val) {
            match &repaired {
                PyValue::Str(s) => return merge_or(s, spec, PyValue::Str(s.clone())),
                PyValue::None => {}
                _ => return repaired,
            }
        }
    }
    raw()
}
