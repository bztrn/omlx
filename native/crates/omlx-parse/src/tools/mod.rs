// SPDX-License-Identifier: Apache-2.0
//! Tool-call parsing (`omlx/api/tool_calling.py`).

use std::collections::BTreeSet;

use regex::Regex;

use crate::py::{PyErr, PyErrKind, PyValue};

pub mod coerce;
pub mod dialects;
pub mod gemma4;
pub mod parse;
pub mod spans;

/// A parsed tool call. The caller assigns the `call_...` id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub name: String,
    /// The arguments as a JSON object string.
    pub arguments: String,
}

/// The tokenizer's native tool parser, known by its Python module name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeParser {
    pub module: Option<String>,
}

/// The tokenizer attributes the tool-call code reads. `None` is an absent or `None` attribute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenizerProfile {
    pub has_tool_calling: Option<bool>,
    pub tool_call_start: Option<String>,
    pub tool_call_end: Option<String>,
    pub chat_template: Option<String>,
    pub think_start: Option<String>,
    pub name_or_path: Option<String>,
    pub tool_parser: Option<NativeParser>,
}

/// Parsers that stay outside this crate (ruling R5).
pub trait ExternalParsers {
    /// `tokenizer.tool_parser(text, tools)`: a dict or a list of dicts with `name` and `arguments`.
    fn native(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;
    /// `omlx.patches.k2_horizon.tool_parser.parse_tool_groups(text, tools)` as `[cleaned_text, calls]`.
    fn k2_groups(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;
}

/// No external parsers: every call fails with `ValueError`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoExternalParsers;

impl ExternalParsers for NoExternalParsers {
    fn native(&self, _text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        Err(PyErr::new(PyErrKind::ValueError, "no native tool parser"))
    }

    fn k2_groups(&self, _text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        Err(PyErr::new(PyErrKind::ValueError, "no K2 group parser"))
    }
}

/// Text with the calls removed, and the calls (`None` when there are none).
pub type ParseResult = (String, Option<Vec<ToolCall>>);

/// Parsed tool calls plus sanitized reasoning text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallExtraction {
    pub cleaned_text: String,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub cleaned_thinking: String,
    pub tool_calls_from_thinking: bool,
    pub parse_errors: Vec<String>,
}

/// Function names of OpenAI-format tool definitions.
pub fn extract_tool_names(tools: Option<&PyValue>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(PyValue::List(items) | PyValue::Tuple(items)) = tools {
        for tool in items {
            if let Some(PyValue::Dict(func)) = tool.as_dict().and_then(|t| t.get_str("function"))
                && let Some(PyValue::Str(name)) = func.get_str("name")
                && !name.is_empty()
            {
                names.insert(name.clone());
            }
        }
    }
    names
}

/// Whether a payload starts like a call: a bracket, `call:`, or a declared tool name.
pub fn opens_call(payload: &str, tools: Option<&PyValue>) -> bool {
    let start = payload.trim_start_matches(crate::py::text::is_space);
    if start.starts_with(['<', '{', '[']) || start.starts_with("call:") {
        return true;
    }
    extract_tool_names(tools).iter().any(|name| {
        Regex::new(&format!(
            r"^{}{}*[(\[{{<:]",
            regex::escape(name),
            crate::py::text::RE_SPACE
        ))
        .is_ok_and(|re| re.is_match(start))
    })
}

/// Whether a chat template writes qwen3_coder calls with no newline (MiMo).
pub fn is_mimo_tool_template(template: Option<&str>) -> bool {
    template.is_some_and(|t| t.contains("<tool_call><function="))
}
