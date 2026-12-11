// SPDX-License-Identifier: Apache-2.0
//! Python values as the parsers see them.

use indexmap::IndexMap;

use super::{PyErr, PyErrKind};

/// A Python `int` of any size, kept as its canonical decimal text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PyInt(String);

impl PyInt {
    /// Parses ASCII digits with an optional leading `-` and normalises them.
    pub fn from_decimal(s: &str) -> Option<Self> {
        let (neg, digits) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Some(Self("0".to_string()));
        }
        Some(Self(if neg {
            format!("-{trimmed}")
        } else {
            trimmed.to_string()
        }))
    }

    /// The value of an `i64`.
    pub fn from_i64(v: i64) -> Self {
        Self(v.to_string())
    }

    /// Canonical decimal text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The value when it fits in an `i64`.
    pub fn to_i64(&self) -> Option<i64> {
        self.0.parse().ok()
    }

    /// Whether the value is zero.
    pub fn is_zero(&self) -> bool {
        self.0 == "0"
    }
}

/// A Python value.
///
/// Drop is iterative, so a value nested as deep as `json::MAX_DEPTH` frees on
/// any stack. The derived `Clone`, `PartialEq` and `Debug` recurse once per
/// level and must not be used on untrusted values of unbounded depth.
#[derive(Clone, Debug, PartialEq)]
pub enum PyValue {
    None,
    Bool(bool),
    Int(PyInt),
    Float(f64),
    Str(String),
    List(Vec<PyValue>),
    Tuple(Vec<PyValue>),
    Dict(PyDict),
    /// A value of another type, known only by its type name.
    Opaque(String),
}

impl PyValue {
    /// `type(value).__name__`; opaque values report `object`.
    pub fn type_name(&self) -> &'static str {
        match self {
            PyValue::None => "NoneType",
            PyValue::Bool(_) => "bool",
            PyValue::Int(_) => "int",
            PyValue::Float(_) => "float",
            PyValue::Str(_) => "str",
            PyValue::List(_) => "list",
            PyValue::Tuple(_) => "tuple",
            PyValue::Dict(_) => "dict",
            PyValue::Opaque(_) => "object",
        }
    }

    /// The text of a `str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PyValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The mapping of a `dict`.
    pub fn as_dict(&self) -> Option<&PyDict> {
        match self {
            PyValue::Dict(d) => Some(d),
            _ => None,
        }
    }

    /// `bool(value)`.
    pub fn truthy(&self) -> bool {
        match self {
            PyValue::None => false,
            PyValue::Bool(b) => *b,
            PyValue::Int(i) => !i.is_zero(),
            PyValue::Float(x) => *x != 0.0,
            PyValue::Str(s) => !s.is_empty(),
            PyValue::List(v) | PyValue::Tuple(v) => !v.is_empty(),
            PyValue::Dict(d) => !d.is_empty(),
            PyValue::Opaque(_) => true,
        }
    }
}

// Moves the direct children of `value` into `out`.
fn take_children(value: &mut PyValue, out: &mut Vec<PyValue>) {
    match value {
        PyValue::List(items) | PyValue::Tuple(items) => out.append(items),
        PyValue::Dict(dict) => {
            for (key, item) in std::mem::take(&mut dict.map).into_values() {
                out.push(key);
                out.push(item);
            }
        }
        _ => {}
    }
}

impl Drop for PyValue {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        take_children(self, &mut pending);
        while let Some(mut value) = pending.pop() {
            take_children(&mut value, &mut pending);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    None,
    Num(String),
    Float(u64),
    Unique(usize),
    Ellipsis,
    Str(String),
    Tuple(Vec<Key>),
}

/// A Python `dict`: insertion order, Python key equality (`1 == 1.0 == True`).
#[derive(Clone, Debug, Default)]
pub struct PyDict {
    map: IndexMap<Key, (PyValue, PyValue)>,
    nans: usize,
}

impl PartialEq for PyDict {
    fn eq(&self, other: &Self) -> bool {
        self.map.len() == other.map.len()
            && self
                .map
                .iter()
                .all(|(k, (_, v))| other.map.get(k).is_some_and(|(_, w)| v == w))
    }
}

impl PyDict {
    /// An empty dict.
    pub fn new() -> Self {
        Self::default()
    }

    fn key(&mut self, key: &PyValue) -> Result<Key, PyErr> {
        Ok(match key {
            PyValue::None => Key::None,
            PyValue::Bool(b) => Key::Num(if *b { "1" } else { "0" }.to_string()),
            PyValue::Int(i) => Key::Num(i.as_str().to_string()),
            PyValue::Float(x) if x.is_nan() => self.unique(),
            PyValue::Opaque(name) if name == "ellipsis" => Key::Ellipsis,
            // Hashable values known only by type compare equal to nothing else.
            PyValue::Opaque(name) if name == "bytes" || name == "complex" => self.unique(),
            PyValue::Float(x) => integral_key(*x).unwrap_or(Key::Float(x.to_bits())),
            PyValue::Str(s) => Key::Str(s.clone()),
            PyValue::Tuple(items) => {
                let mut keys = Vec::with_capacity(items.len());
                for item in items {
                    keys.push(self.key(item)?);
                }
                Key::Tuple(keys)
            }
            other => {
                return Err(PyErr::new(
                    PyErrKind::TypeError,
                    format!("unhashable type: '{}'", other.type_name()),
                ));
            }
        })
    }

    fn unique(&mut self) -> Key {
        self.nans += 1;
        Key::Unique(self.nans)
    }

    fn lookup_key(&self, key: &PyValue) -> Option<Key> {
        let mut probe = PyDict {
            map: IndexMap::new(),
            nans: usize::MAX / 2,
        };
        probe.key(key).ok()
    }

    /// `d[key] = value`; the first key object and its position are kept.
    pub fn insert(&mut self, key: PyValue, value: PyValue) -> Result<(), PyErr> {
        let k = self.key(&key)?;
        match self.map.get_mut(&k) {
            Some(slot) => slot.1 = value,
            None => {
                self.map.insert(k, (key, value));
            }
        }
        Ok(())
    }

    /// `d.get(key)`.
    pub fn get(&self, key: &PyValue) -> Option<&PyValue> {
        let k = self.lookup_key(key)?;
        self.map.get(&k).map(|(_, v)| v)
    }

    /// `d.get("key")`.
    pub fn get_str(&self, key: &str) -> Option<&PyValue> {
        self.map.get(&Key::Str(key.to_string())).map(|(_, v)| v)
    }

    /// Moves out the value of `d["key"]`, leaving `None` in its place.
    pub fn take_str(&mut self, key: &str) -> Option<PyValue> {
        self.map
            .get_mut(&Key::Str(key.to_string()))
            .map(|(_, v)| std::mem::replace(v, PyValue::None))
    }

    /// Items in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&PyValue, &PyValue)> {
        self.map.values().map(|(k, v)| (k, v))
    }

    /// `len(d)`.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `not d`.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

fn integral_key(x: f64) -> Option<Key> {
    // Integral floats below 2**127 compare equal to the int of the same value.
    if !x.is_finite() || x.fract() != 0.0 || x.abs() >= 1.7e38 {
        return None;
    }
    Some(Key::Num((x as i128).to_string()))
}
