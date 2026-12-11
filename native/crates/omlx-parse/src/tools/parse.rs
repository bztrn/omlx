// SPDX-License-Identifier: Apache-2.0
//! `parse_tool_calls` and the public entry points built on it.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use jsonschema::{Draft, PatternOptions, PatternSyntax};
use regex::Regex;
use serde_json::{Map, Number, Value};

use super::coerce::{
    build_tool_call, coerce_param_value, is_container_type, matches_union_type,
    tool_param_properties, union_keyword_types,
};
use super::dialects::{
    parse_attribute_function_tool_calls, parse_bracket_tool_calls, parse_hermes_tool_calls,
    parse_namespaced_tool_calls, parse_xml_tool_calls,
};
use super::gemma4::{parse_gemma4_tool_call_fallback, parse_k2_tool_calls, remap_tool_call_names};
use super::spans::{
    AttrOpen, SuffixChars, XML_FUNCTION_OPEN, attr_element_open_search, attr_function_open_at,
    find_attr_function_span, find_marker_span_end_with, iter_xml_parameters, marker_payloads,
    naked_function_end, repair_parameter_open_tags, skip_ws, strip_marker_spans,
    wrap_naked_function_calls,
};
use super::{
    ExternalParsers, NoExternalParsers, ParseResult, TokenizerProfile, ToolCall,
    ToolCallExtraction, extract_tool_names, is_mimo_tool_template, opens_call,
};
use crate::py::json::{MAX_DEPTH, loads};
use crate::py::text::{RE_WORD, py_lstrip, py_rstrip, py_strip};
use crate::py::{PyDict, PyValue};
use crate::stream_filter::{FilterOptions, ToolCallStreamFilter};
use crate::thinking::{ExtractOptions, ThinkingTokenizer, extract_thinking, leading_thinking_only};

const K2_START: &str = "<ifm|tool_calls>";
const DSML_CALLS_START: &str = "<\u{ff5c}DSML\u{ff5c} calls>";
const DSML_INVOKE: &str = "<\u{ff5c}DSML\u{ff5c} invoke";
const GEMMA4_START: &str = "<|tool_call>";
const HERMES_START: &str = "<|tool_call_start|>";
const HERMES_END: &str = "<|tool_call_end|>";
const QWEN3_CODER_MODULES: [&str; 2] = [
    "mlx_lm.tool_parsers.qwen3_coder",
    "mlx_vlm.tools.parsers.qwen3_coder",
];
const VALIDATION_STACK: usize = 64 * 1024 * 1024;
static NONE: PyValue = PyValue::None;

static QWEN_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"<tool_call>|<function=[^\s\x1c-\x1f>]+>").ok());
static NAMESPACED_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"<([A-Za-z_][{RE_WORD}.\-]*):tool_call>")).ok());

impl ThinkingTokenizer for TokenizerProfile {
    fn attr(&self, name: &str) -> Option<&str> {
        match name {
            "think_start" => self.think_start.as_deref(),
            "name_or_path" => self.name_or_path.as_deref(),
            _ => None,
        }
    }

    fn id_attr(&self, _name: &str) -> Option<i64> {
        None
    }

    fn token_id(&self, _token: &str) -> Option<i64> {
        None
    }

    fn encode(&self, _text: &str) -> Option<Vec<i64>> {
        None
    }
}

fn find_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(needle).map(|i| from + i)
}

fn tool_call_start(tokenizer: Option<&TokenizerProfile>) -> Option<&str> {
    tokenizer.and_then(|t| t.tool_call_start.as_deref())
}

// `re.sub(r"<think>.*?</think>", "", text, flags=re.DOTALL)`.
fn remove_think_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(open) = find_from(text, "<think>", pos) {
        let Some(close) = find_from(text, "</think>", open + "<think>".len()) else {
            break;
        };
        out.push_str(&text[pos..open]);
        pos = close + "</think>".len();
    }
    out.push_str(&text[pos..]);
    out
}

fn strip_thinking(text: &str, tokenizer: Option<&TokenizerProfile>) -> String {
    if leading_thinking_only(tokenizer.map(|t| t as &dyn ThinkingTokenizer)) {
        let opts = ExtractOptions {
            leading_only: true,
            ..ExtractOptions::default()
        };
        py_strip(&extract_thinking(text, opts).1).to_string()
    } else {
        py_strip(&remove_think_blocks(text)).to_string()
    }
}

// `attr_open_re.search(text, from)`. An `<invoke ...>` match cannot overlap a
// `<function ...>` one, so skipping it equals searching the function-only pattern.
fn attr_open_search(text: &str, from: usize, bare_invoke: bool) -> Option<AttrOpen> {
    let mut from = from;
    while let Some(open) = attr_element_open_search(text, from) {
        if bare_invoke || open.kind == "function" {
            return Some(open);
        }
        from = open.end;
    }
    None
}

// `attr_open_re.match(text, idx)`.
fn attr_open_match(text: &str, idx: usize, bare_invoke: bool) -> Option<AttrOpen> {
    if bare_invoke {
        attr_element_open_search(text, idx).filter(|open| open.start == idx)
    } else {
        attr_function_open_at(text, idx)
    }
}

fn filter_for(
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    consume_dsml_separator: bool,
) -> ToolCallStreamFilter {
    ToolCallStreamFilter::new(
        tokenizer,
        FilterOptions {
            tool_names: extract_tool_names(tools),
            consume_dsml_separator,
            capture_ordered_segments: false,
        },
        Arc::new(NoExternalParsers),
    )
}

// The leading attribute-function envelopes of `cleaned`, selected outer envelope
// first: (prose before and between them plus the remainder's leading
// whitespace, their calls, the remainder).
fn split_attr_calls(
    cleaned: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    bare_invoke: bool,
) -> Option<(String, Vec<ToolCall>, String)> {
    if !tools.is_some_and(PyValue::truthy) || attr_open_search(cleaned, 0, bare_invoke).is_none() {
        return None;
    }
    let finder = filter_for(tokenizer, tools, true);
    let mut pos = 0;
    let mut prose = String::new();
    let mut attr_calls = Vec::new();
    while let Some((start, _, _)) = finder.find_start_envelope(cleaned, pos) {
        let Some(opening) = attr_open_match(cleaned, start, bare_invoke) else {
            break;
        };
        let Some((span_start, span_end, _)) = find_attr_function_span(cleaned, &opening) else {
            break;
        };
        let (_, calls) =
            parse_attribute_function_tool_calls(&cleaned[span_start..span_end], tools, bare_invoke);
        let Some(calls) = calls.filter(|c| !c.is_empty()) else {
            break;
        };
        prose.push_str(&cleaned[pos..span_start]);
        attr_calls.extend(calls);
        pos = span_end;
    }
    if attr_calls.is_empty() {
        return None;
    }
    let remainder = &cleaned[pos..];
    prose.push_str(&remainder[..remainder.len() - py_lstrip(remainder).len()]);
    Some((prose, attr_calls, remainder.to_string()))
}

/// `parse_tool_calls`: the tool calls in model output and the text without them.
/// `parse_errors` collects `"malformed"` when the native parser yields no call from
/// a final span that opens a call.
pub fn parse_tool_calls(
    text: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
    parse_errors: Option<&mut Vec<String>>,
) -> ParseResult {
    let start = tool_call_start(tokenizer);
    if start == Some(K2_START) {
        let (cleaned, calls) = parse_k2_tool_calls(text, tools, external);
        let cleaned = py_strip(&remove_think_blocks(&cleaned)).to_string();
        return (cleaned, calls.filter(|c| !c.is_empty()));
    }
    let (cleaned, mut calls) =
        parse_tool_calls_impl(text, tokenizer, tools, external, parse_errors);
    if let Some(list) = calls.as_mut().filter(|c| !c.is_empty())
        && start != Some(DSML_CALLS_START)
    {
        remap_tool_call_names(list, tools);
    }
    (cleaned, calls)
}

// `_parse_tool_calls_impl`. Python recurses on the text after leading
// attribute-function envelopes; this loop keeps each level's prefix instead.
fn parse_tool_calls_impl(
    text: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
    parse_errors: Option<&mut Vec<String>>,
) -> ParseResult {
    let bare_invoke = is_mimo_tool_template(tokenizer.and_then(|t| t.chat_template.as_deref()));
    let mut levels: Vec<(String, Vec<ToolCall>)> = Vec::new();
    let mut current = text.to_string();
    let mut parse_errors = parse_errors;
    let (mut cleaned, mut calls) = loop {
        let cleaned = strip_thinking(&current, tokenizer);
        match split_attr_calls(&cleaned, tokenizer, tools, bare_invoke) {
            Some((prefix, attr_calls, remainder)) => {
                levels.push((prefix, attr_calls));
                current = remainder;
                parse_errors = None;
            }
            None => {
                break parse_after_attr(
                    &current,
                    cleaned,
                    tokenizer,
                    tools,
                    external,
                    parse_errors,
                    bare_invoke,
                );
            }
        }
    };
    if levels.is_empty() {
        return (cleaned, calls);
    }
    for (prefix, attr_calls) in levels.into_iter().rev() {
        cleaned = py_strip(&format!("{prefix}{cleaned}")).to_string();
        let mut merged = attr_calls;
        merged.extend(calls.take().unwrap_or_default());
        calls = Some(merged);
    }
    (cleaned, calls)
}

fn call_items(mut parsed: PyValue) -> Vec<PyValue> {
    match &mut parsed {
        PyValue::List(items) => std::mem::take(items),
        _ => vec![parsed],
    }
}

// The qwen3_coder parser decodes parameter values itself; re-coerce the ones the
// schema says it got wrong from their raw XML text.
fn recoerce_qwen_arguments(
    payload: &str,
    name: &str,
    arguments: &mut PyDict,
    tools: Option<&PyValue>,
) {
    let props = tool_param_properties(name, tools);
    for (key, val) in iter_xml_parameters(payload) {
        let Some(PyValue::Dict(spec)) = props.get_str(&key) else {
            continue;
        };
        let value = arguments.get_str(&key).unwrap_or(&NONE);
        let declared = spec.get_str("type");
        let union_mismatch = match declared {
            Some(PyValue::List(types)) => matches_union_type(value, types) == Some(false),
            Some(_) => false,
            None => union_keyword_types(spec)
                .is_some_and(|types| matches_union_type(value, &types) == Some(false)),
        };
        let is_str = matches!(value, PyValue::Str(_));
        let untyped_string = declared.is_none() && is_str;
        let container_mismatch = declared
            .and_then(PyValue::as_str)
            .is_some_and(is_container_type)
            && is_str;
        if union_mismatch || untyped_string || container_mismatch {
            let coerced = coerce_param_value(&val, &key, &props, name);
            // A str key is always hashable, so the insert cannot fail.
            let _ = arguments.insert(PyValue::Str(key), coerced);
        }
    }
}

// The native parser on one payload. Calls are appended as they are built, so
// a later item that fails keeps the earlier ones, as in Python. `Err` is the
// exception Python catches.
fn native_calls(
    payload: &str,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
    qwen3_coder: bool,
    out: &mut Vec<ToolCall>,
) -> Result<(), ()> {
    let parsed = external.native(py_strip(payload), tools).map_err(|_| ())?;
    for mut item in call_items(parsed) {
        let PyValue::Dict(item) = &mut item else {
            return Err(());
        };
        let name = item.take_str("name").unwrap_or(PyValue::Str(String::new()));
        let mut arguments = item
            .take_str("arguments")
            .unwrap_or(PyValue::Dict(PyDict::new()));
        if qwen3_coder && let PyValue::Dict(args) = &mut arguments {
            recoerce_qwen_arguments(payload, name.as_str().unwrap_or(""), args, tools);
        }
        // A non-str name fails `FunctionCall` validation, which drops the call.
        if let PyValue::Str(name) = &name {
            out.extend(build_tool_call(name, &arguments));
        }
    }
    Ok(())
}

fn gemma4_calls(payload: &str, out: &mut Vec<ToolCall>) -> bool {
    let Ok(parsed) = parse_gemma4_tool_call_fallback(py_strip(payload)) else {
        return false;
    };
    for item in call_items(parsed) {
        let Some(item) = item.as_dict() else {
            continue;
        };
        let name = item.get_str("name").and_then(PyValue::as_str).unwrap_or("");
        let empty = PyValue::Dict(PyDict::new());
        let arguments = item.get_str("arguments").unwrap_or(&empty);
        out.extend(build_tool_call(name, arguments));
    }
    true
}

fn parse_after_attr(
    text: &str,
    mut cleaned: String,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
    parse_errors: Option<&mut Vec<String>>,
    bare_invoke: bool,
) -> ParseResult {
    if let Some(normalized) = wrap_naked_function_calls(&cleaned) {
        return parse_xml_tool_calls(&normalized, tools);
    }
    let has_tool_calling = tokenizer.and_then(|t| t.has_tool_calling).unwrap_or(false);
    let start = tool_call_start(tokenizer);
    let end = tokenizer.and_then(|t| t.tool_call_end.as_deref());
    if has_tool_calling
        && let (Some(start), Some(parser)) = (start, tokenizer.and_then(|t| t.tool_parser.as_ref()))
    {
        let end = end.unwrap_or("");
        let matches: Vec<String> = if end.is_empty() {
            text.split(start)
                .skip(1)
                .filter(|p| !py_strip(p).is_empty())
                .map(str::to_string)
                .collect()
        } else {
            marker_payloads(text, start, end)
        };
        let qwen3_coder = parser
            .module
            .as_deref()
            .is_some_and(|m| QWEN3_CODER_MODULES.contains(&m));
        let mut tool_calls = Vec::new();
        for raw in &matches {
            let payload = repair_parameter_open_tags(raw);
            if native_calls(&payload, tools, external, qwen3_coder, &mut tool_calls).is_ok() {
                continue;
            }
            if start == GEMMA4_START && gemma4_calls(&payload, &mut tool_calls) {
                continue;
            }
            let wrapped = format!("<tool_call>{payload}</tool_call>");
            if let (_, Some(fallback)) = parse_xml_tool_calls(&wrapped, tools) {
                tool_calls.extend(fallback);
            }
        }
        if !tool_calls.is_empty() {
            if !end.is_empty() {
                cleaned = py_strip(&strip_marker_spans(&cleaned, start, end)).to_string();
            } else if let Some(idx) = cleaned.find(start) {
                cleaned = py_strip(&cleaned[..idx]).to_string();
            }
            return (cleaned, Some(tool_calls));
        }
        if let (Some(errors), Some(last)) = (parse_errors, matches.last()) {
            let suffix = if end.is_empty() { py_rstrip(last) } else { end };
            if py_rstrip(text).ends_with(suffix) && opens_call(last, tools) {
                errors.push("malformed".to_string());
            }
        }
    }

    if cleaned.contains("<tool_call>") {
        return parse_xml_tool_calls(&cleaned, tools);
    }
    if let Some(caps) = NAMESPACED_OPEN_RE
        .as_ref()
        .and_then(|re| re.captures(&cleaned))
        && let Some(ns) = caps.get(1)
    {
        return parse_namespaced_tool_calls(&cleaned, ns.as_str(), tools);
    }
    if attr_open_search(&cleaned, 0, bare_invoke).is_some() {
        let result = parse_attribute_function_tool_calls(&cleaned, tools, bare_invoke);
        if result.1.is_some() {
            return result;
        }
    }
    if cleaned.contains(HERMES_START) {
        let result = parse_hermes_tool_calls(&cleaned);
        if result.1.is_some() {
            return result;
        }
    }
    if cleaned.contains("[Calling tool:") || cleaned.contains("[Tool call:") {
        return parse_bracket_tool_calls(&cleaned);
    }

    // Parsing failed: strip the known markers so control markup never leaks.
    if has_tool_calling {
        match (
            start.filter(|s| !s.is_empty()),
            end.filter(|e| !e.is_empty()),
        ) {
            (Some(start), Some(end)) => {
                cleaned = py_strip(&strip_marker_spans(&cleaned, start, end)).to_string();
            }
            (Some(start), None) => {
                if let Some(idx) = cleaned.find(start) {
                    cleaned = py_strip(&cleaned[..idx]).to_string();
                }
            }
            _ => {}
        }
    }
    if cleaned.contains(HERMES_START) {
        cleaned = py_strip(&strip_marker_spans(&cleaned, HERMES_START, HERMES_END)).to_string();
    }
    (cleaned, None)
}

/// `sanitize_tool_call_markup`: removes tool-call control markup, keeping the prose.
pub fn sanitize_tool_call_markup(
    text: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
) -> String {
    if text.is_empty() {
        return String::new();
    }
    if tool_call_start(tokenizer) == Some(DSML_CALLS_START) {
        return py_strip(text).to_string();
    }
    let mut filter = filter_for(tokenizer, tools, false);
    let mut cleaned = filter.feed(text);
    cleaned.push_str(&filter.finish());
    py_strip(&cleaned).to_string()
}

fn qwen_search(text: &str, from: usize) -> Option<(usize, usize, bool)> {
    let m = QWEN_OPEN_RE.as_ref()?.find_at(text, from)?;
    Some((m.start(), m.end(), m.as_str() == "<tool_call>"))
}

// `{name: parameters}` of the declared tools; entries Python would fail to index
// are skipped.
fn tool_schemas(tools: Option<&PyValue>) -> HashMap<String, PyValue> {
    let mut schemas = HashMap::new();
    let Some(PyValue::List(items) | PyValue::Tuple(items)) = tools else {
        return schemas;
    };
    for tool in items {
        let Some(PyValue::Dict(func)) = tool.as_dict().and_then(|t| t.get_str("function")) else {
            continue;
        };
        let Some(PyValue::Str(name)) = func.get_str("name") else {
            continue;
        };
        let schema = func
            .get_str("parameters")
            .cloned()
            .unwrap_or(PyValue::Dict(PyDict::new()));
        schemas.insert(name.clone(), schema);
    }
    schemas
}

fn to_json(value: &PyValue, depth: usize) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    Some(match value {
        PyValue::None => Value::Null,
        PyValue::Bool(b) => Value::Bool(*b),
        PyValue::Int(i) => serde_json::from_str::<Number>(i.as_str())
            .ok()
            .map(Value::Number)?,
        PyValue::Float(x) => Value::Number(Number::from_f64(*x)?),
        PyValue::Str(s) => Value::String(s.clone()),
        PyValue::List(items) | PyValue::Tuple(items) => Value::Array(
            items
                .iter()
                .map(|item| to_json(item, depth + 1))
                .collect::<Option<_>>()?,
        ),
        PyValue::Dict(d) => {
            let mut map = Map::new();
            for (k, v) in d.iter() {
                map.insert(k.as_str()?.to_string(), to_json(v, depth + 1)?);
            }
            Value::Object(map)
        }
        PyValue::Opaque(_) => return None,
    })
}

// The draft Python's `validator_for` picks: its known `$schema` URIs, with an
// empty fragment dropped, and the latest draft for anything else. Draft 3 has no
// counterpart in the crate and maps to draft 4.
fn python_draft(schema: &Value) -> Draft {
    let Some(uri) = schema.get("$schema").and_then(Value::as_str) else {
        return Draft::Draft202012;
    };
    match uri.strip_suffix('#').unwrap_or(uri) {
        "http://json-schema.org/draft-03/schema" | "http://json-schema.org/draft-04/schema" => {
            Draft::Draft4
        }
        "http://json-schema.org/draft-06/schema" => Draft::Draft6,
        "http://json-schema.org/draft-07/schema" => Draft::Draft7,
        "https://json-schema.org/draft/2019-09/schema" => Draft::Draft201909,
        _ => Draft::Draft202012,
    }
}

// `jsonschema.validate(json.loads(arguments), schema)` succeeds. Python passes
// no format checker, so `format` is never asserted, and `pattern` runs through
// `re.search`, whose syntax and Unicode classes fancy-regex shares more closely
// than the crate's ECMA-262 translation. Decoding, conversion, validation and
// drop of the instance all run on a thread with a larger stack, since
// conversion and validation recurse over the decoded value.
fn schema_valid(arguments: &str, schema: &PyValue) -> bool {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(VALIDATION_STACK)
            .spawn_scoped(scope, || {
                let Ok(instance) = loads(arguments, true) else {
                    return false;
                };
                let (Some(instance), Some(schema)) = (to_json(&instance, 0), to_json(schema, 0))
                else {
                    return false;
                };
                jsonschema::options()
                    .with_draft(python_draft(&schema))
                    .should_validate_formats(false)
                    .with_pattern_options(
                        PatternOptions::fancy_regex().syntax(PatternSyntax::Engine),
                    )
                    .build(&schema)
                    .is_ok_and(|v| v.is_valid(&instance))
            })
            .is_ok_and(|handle| handle.join().unwrap_or(false))
    })
}

// A recovered call is complete: container parameters decode as JSON and the
// arguments satisfy the declared schema.
fn recovered_call_valid(call: &ToolCall, schema: &PyValue, params_text: &str) -> bool {
    let Some(schema_dict) = schema.as_dict() else {
        return false;
    };
    let empty = PyDict::new();
    let properties = match schema_dict.get_str("properties") {
        None => &empty,
        Some(PyValue::Dict(props)) => props,
        Some(_) => return false,
    };
    for (key, value) in iter_xml_parameters(params_text) {
        let declared = match properties.get_str(&key) {
            None => None,
            Some(PyValue::Dict(spec)) => spec.get_str("type").and_then(PyValue::as_str),
            Some(_) => return false,
        };
        if matches!(declared, Some("object" | "array")) && loads(&value, true).is_err() {
            return false;
        }
    }
    schema_valid(&call.arguments, schema)
}

/// `parse_qwen_tool_calls`: recovers complete Qwen functions whose outer close is
/// missing at a normal stop, reporting `"incomplete"` and `"malformed"` envelopes.
pub fn parse_qwen_tool_calls(
    text: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    finish_reason: &str,
    external: &dyn ExternalParsers,
) -> (String, Option<Vec<ToolCall>>, Vec<String>) {
    let open_len = XML_FUNCTION_OPEN.len();
    let mut calls = Vec::new();
    let mut prose = String::new();
    let mut errors = Vec::new();
    let mut pos = 0;
    let mut chars = SuffixChars::new(text);
    while let Some((start, match_end, paired)) = qwen_search(text, pos) {
        prose.push_str(&text[pos..start]);
        let mut found = if paired {
            find_marker_span_end_with(text, match_end, "</tool_call>", &mut chars)
        } else {
            None
        };
        let mut recovered = false;
        let function_start = if paired {
            skip_ws(text, match_end)
        } else {
            start
        };
        let opens_function = text[function_start..].starts_with(XML_FUNCTION_OPEN);
        let mut function_end = None;
        if opens_function {
            let scan_end = found.map_or(text.len(), |f| f.0).max(function_start);
            if let Some(rel) = naked_function_end(&text[function_start..scan_end], open_len) {
                let end = function_start + rel;
                function_end = Some(end);
                // The outer close belongs to a later call: split here.
                if paired
                    && let Some((close, _)) = found
                    && end < close
                    && qwen_search(&text[end..close], 0).is_some()
                {
                    found = None;
                }
            } else if paired
                && found.is_some()
                && finish_reason == "stop"
                && qwen_search(text, function_start + open_len).is_none()
                && let Some(rel) = naked_function_end(&text[function_start..], open_len)
            {
                let candidate = function_start + rel;
                if py_strip(&text[candidate..]).is_empty() {
                    function_end = Some(candidate);
                    found = None;
                }
            }
        }
        let (end, envelope) = match found.filter(|_| paired) {
            Some((_, span_end)) => (span_end, text[start..span_end].to_string()),
            None => {
                let complete = function_end.filter(|&end| {
                    let rest = &text[end..];
                    !(paired
                        && (finish_reason != "stop"
                            || (!py_strip(rest).is_empty()
                                && qwen_search(py_lstrip(rest), 0).is_none_or(|m| m.0 != 0))))
                });
                let Some(end) = complete else {
                    errors.push("incomplete".to_string());
                    pos = text.len();
                    break;
                };
                recovered = paired;
                (
                    end,
                    format!("<tool_call>{}</tool_call>", &text[function_start..end]),
                )
            }
        };
        let mut parsed = if let Some((close, _)) = found.filter(|_| paired && opens_function)
            && function_end.is_none_or(|fe| fe > close)
        {
            None
        } else if recovered {
            parse_xml_tool_calls(&envelope, tools).1
        } else {
            parse_tool_calls(&envelope, tokenizer, tools, external, None).1
        };
        if recovered && let Some(list) = parsed.as_ref().filter(|p| !p.is_empty()) {
            let schemas = tool_schemas(tools);
            let params_text = &text[function_start..end];
            let valid = list.iter().all(|call| {
                schemas
                    .get(&call.name)
                    .is_some_and(|schema| recovered_call_valid(call, schema, params_text))
            });
            if !valid {
                parsed = None;
            }
        }
        match parsed.filter(|p| !p.is_empty()) {
            Some(list) => calls.extend(list),
            None => errors.push("malformed".to_string()),
        }
        pos = end;
        if !paired {
            let after = skip_ws(text, pos);
            if text[after..].starts_with("</tool_call>") {
                pos = after + "</tool_call>".len();
            }
        }
    }
    prose.push_str(&text[pos..]);
    if pos == 0 {
        let (cleaned, parsed) = parse_tool_calls(text, tokenizer, tools, external, None);
        return (cleaned, parsed, Vec::new());
    }
    (
        py_strip(&prose).to_string(),
        (!calls.is_empty()).then_some(calls),
        errors,
    )
}

/// `extract_tool_calls_with_thinking`: tool calls from the content, or else from the
/// reasoning (validated against `tools`), plus the sanitized reasoning text.
pub fn extract_tool_calls_with_thinking(
    thinking_content: &str,
    regular_content: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    finish_reason: Option<&str>,
    external: &dyn ExternalParsers,
) -> ToolCallExtraction {
    let tools_truthy = tools.is_some_and(PyValue::truthy);
    let mut parse_errors: Vec<String> = Vec::new();
    let mut rejected: Vec<String> = Vec::new();
    let qwen3_coder = tokenizer
        .and_then(|t| t.tool_parser.as_ref())
        .and_then(|p| p.module.as_deref())
        .is_some_and(|m| QWEN3_CODER_MODULES.contains(&m));
    let (mut cleaned_text, mut tool_calls) = match finish_reason {
        Some(reason) if tools_truthy && qwen3_coder => {
            let (cleaned, calls, errors) =
                parse_qwen_tool_calls(regular_content, tokenizer, tools, reason, external);
            parse_errors = errors;
            (cleaned, calls)
        }
        _ => parse_tool_calls(
            regular_content,
            tokenizer,
            tools,
            external,
            Some(&mut rejected),
        ),
    };

    let start = tool_call_start(tokenizer);
    let has_calls = |calls: &Option<Vec<ToolCall>>| calls.as_ref().is_some_and(|c| !c.is_empty());
    if tools_truthy
        && !has_calls(&tool_calls)
        && start == Some(DSML_CALLS_START)
        && regular_content.contains(DSML_CALLS_START)
    {
        let mut errors = Vec::new();
        let end = tokenizer
            .and_then(|t| t.tool_call_end.as_deref())
            .unwrap_or("");
        if marker_payloads(regular_content, DSML_CALLS_START, end)
            .iter()
            .any(|payload| py_lstrip(payload).starts_with(DSML_INVOKE))
        {
            errors.push("malformed".to_string());
        }
        let mut filter = filter_for(tokenizer, tools, true);
        let mut visible = filter.feed(regular_content);
        visible.push_str(&filter.finish());
        if filter.recovery_candidate_is_payload()
            && filter
                .take_recovery_candidate()
                .starts_with(DSML_CALLS_START)
        {
            cleaned_text = py_strip(&visible).to_string();
            errors.push("incomplete".to_string());
        }
        parse_errors = errors;
        rejected.clear();
    }

    let cleaned_thinking = sanitize_tool_call_markup(thinking_content, tokenizer, tools);
    let mut tool_calls_from_thinking = false;

    if !has_calls(&tool_calls) && !thinking_content.is_empty() && start != Some(DSML_CALLS_START) {
        tool_calls = parse_tool_calls(thinking_content, tokenizer, tools, external, None).1;
        tool_calls_from_thinking = has_calls(&tool_calls);
        if tool_calls_from_thinking {
            match tools {
                None => {
                    if !py_strip(regular_content).is_empty() {
                        tool_calls = None;
                        tool_calls_from_thinking = false;
                    }
                }
                Some(_) => {
                    let valid_names = extract_tool_names(tools);
                    let kept: Vec<ToolCall> = tool_calls
                        .take()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|tc| valid_names.contains(&tc.name))
                        .collect();
                    if kept.is_empty() {
                        tool_calls_from_thinking = false;
                    } else {
                        tool_calls = Some(kept);
                    }
                }
            }
        }
    }

    if tools_truthy
        && !has_calls(&tool_calls)
        && parse_errors.is_empty()
        && (finish_reason == Some("tool_calls")
            || (finish_reason == Some("stop") && !rejected.is_empty()))
    {
        parse_errors = vec!["malformed".to_string()];
    }

    ToolCallExtraction {
        cleaned_text,
        tool_calls,
        cleaned_thinking,
        tool_calls_from_thinking,
        parse_errors,
    }
}

/// `parse_tool_calls_with_thinking_fallback`: calls from the content, else from the
/// reasoning; the text always comes from the content.
pub fn parse_tool_calls_with_thinking_fallback(
    thinking_content: &str,
    regular_content: &str,
    tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
) -> ParseResult {
    let result = extract_tool_calls_with_thinking(
        thinking_content,
        regular_content,
        tokenizer,
        tools,
        None,
        external,
    );
    (result.cleaned_text, result.tool_calls)
}
