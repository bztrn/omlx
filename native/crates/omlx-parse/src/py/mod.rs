// SPDX-License-Identifier: Apache-2.0
//! Python semantics the parsers depend on.

pub mod expr;
pub(crate) mod expr_lex;
pub mod json;
pub mod num;
pub mod text;
pub mod value;

pub use value::{PyDict, PyInt, PyValue};

/// The Python exception classes the parse chain distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PyErrKind {
    ValueError,
    KeyError,
    TypeError,
    AttributeError,
    SyntaxError,
    RecursionError,
}

impl PyErrKind {
    const ALL: [PyErrKind; 6] = [
        PyErrKind::ValueError,
        PyErrKind::KeyError,
        PyErrKind::TypeError,
        PyErrKind::AttributeError,
        PyErrKind::SyntaxError,
        PyErrKind::RecursionError,
    ];

    /// The Python class name.
    pub fn name(self) -> &'static str {
        match self {
            PyErrKind::ValueError => "ValueError",
            PyErrKind::KeyError => "KeyError",
            PyErrKind::TypeError => "TypeError",
            PyErrKind::AttributeError => "AttributeError",
            PyErrKind::SyntaxError => "SyntaxError",
            PyErrKind::RecursionError => "RecursionError",
        }
    }

    /// The kind for a Python class name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// A Python exception: its class and message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}: {message}", kind.name())]
pub struct PyErr {
    pub kind: PyErrKind,
    pub message: String,
}

impl PyErr {
    /// An exception of `kind` with `message`.
    pub fn new(kind: PyErrKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}
