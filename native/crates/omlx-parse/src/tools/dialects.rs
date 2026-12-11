// SPDX-License-Identifier: Apache-2.0
//! Envelope dialect parsers: `<tool_call>` XML, namespaced `<ns:tool_call>`,
//! bare attribute-style elements, Hermes `<|tool_call_start|>` and bracket text.

use std::sync::LazyLock;

use regex::Regex;

use super::coerce::{build_tool_call, coerce_param_value, tool_param_properties};
use super::spans::{
    AttrOpen, XML_FUNCTION_CLOSE, attr_element_open_search, attr_function_open_at,
    find_attr_function_span, iter_attr_xml_parameters, iter_xml_parameters, marker_payloads,
    repair_parameter_open_tags, strip_marker_spans,
};
use super::{ParseResult, ToolCall, extract_tool_names};
use crate::py::expr::{
    Expr, ParseFailure, literal_eval_expr, parse_eval, parse_eval_classified, unparse,
};
use crate::py::json::loads;
use crate::py::text::{RE_SPACE, RE_WORD, is_space, is_word, py_lstrip, py_strip};
use crate::py::{PyDict, PyErrKind, PyValue};

const XML_START: &str = "<tool_call>";
const XML_END: &str = "</tool_call>";
const HERMES_START: &str = "<|tool_call_start|>";
const HERMES_END: &str = "<|tool_call_end|>";
const BRACKET_PREFIXES: [&str; 2] = ["[Calling tool:", "[Tool call:"];

static ATTR_FUNCTION_SEARCH_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"<(function){RE_SPACE}+name="([^"]+)"{RE_SPACE}*>"#
    ))
    .ok()
});
static INVOKE_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r#"<invoke{RE_SPACE}+name="([^"]+)">"#)).ok());
static PARAMETER_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r#"<parameter{RE_SPACE}+name="([^"]+)">"#)).ok());

fn find_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(needle).map(|i| from + i)
}

fn set_arg(arguments: &mut PyDict, key: &str, value: PyValue) {
    // A str key is always hashable, so the insert cannot fail.
    let _ = arguments.insert(PyValue::Str(key.to_owned()), value);
}

// `_build_tool_call(name, arguments)` where `name` may be any JSON value;
// pydantic rejects a non-`str` name, which drops the call.
fn build_from_value(name: &PyValue, arguments: &PyValue) -> Option<ToolCall> {
    build_tool_call(name.as_str()?, arguments)
}

// `name` and `arguments` of a decoded JSON object, `None` for any other value.
fn json_name_and_arguments(content: &str, strict: bool) -> Option<(PyValue, PyValue)> {
    let mut decoded = loads(content, strict).ok()?;
    let PyValue::Dict(parsed) = &mut decoded else {
        return None;
    };
    let name = parsed
        .take_str("name")
        .unwrap_or_else(|| PyValue::Str(String::new()));
    let arguments = parsed
        .take_str("arguments")
        .unwrap_or_else(|| PyValue::Dict(PyDict::new()));
    Some((name, arguments))
}

fn coerced_arguments(
    params: Vec<(String, String)>,
    func_name: &str,
    tools: Option<&PyValue>,
) -> PyValue {
    let props = tool_param_properties(func_name, tools);
    let mut arguments = PyDict::new();
    for (key, val) in params {
        let value = coerce_param_value(&val, &key, &props, func_name);
        set_arg(&mut arguments, &key, value);
    }
    PyValue::Dict(arguments)
}

// `re.match(r"<function=([\w.-]+)>", content)`: the name and the match end.
fn qwen_function_open(content: &str) -> Option<(&str, usize)> {
    let rest = content.strip_prefix("<function=")?;
    let name_len: usize = rest
        .chars()
        .take_while(|&c| is_word(c) || c == '.' || c == '-')
        .map(char::len_utf8)
        .sum();
    if name_len == 0 || !rest[name_len..].starts_with('>') {
        return None;
    }
    Some((&rest[..name_len], "<function=".len() + name_len + 1))
}

// `re.findall(r"<open>(.*?)<close>", content)`; without `dotall` the
// captured text cannot contain `\n`.
fn findall_lazy<'a>(content: &'a str, open: &str, close: &str, dotall: bool) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(start) = find_from(content, open, pos) {
        let body = start + open.len();
        let line_end = if dotall {
            None
        } else {
            find_from(content, "\n", body)
        };
        let window = &content[..line_end.unwrap_or(content.len())];
        match find_from(window, close, body) {
            Some(end) => {
                out.push(&content[body..end]);
                pos = end + close.len();
            }
            None if line_end.is_none() => break,
            None => pos = start + 1,
        }
    }
    out
}

fn xml_qwen_call(content: &str, tools: Option<&PyValue>) -> Option<Option<ToolCall>> {
    let (func_name, open_end) = qwen_function_open(content)?;
    let func_close = content.rfind(XML_FUNCTION_CLOSE)?;
    if func_close < open_end {
        return None;
    }
    let params_text = repair_parameter_open_tags(&content[open_end..func_close]);
    let arguments = coerced_arguments(iter_xml_parameters(&params_text), func_name, tools);
    Some(build_tool_call(func_name, &arguments))
}

fn xml_attribute_call(content: &str, tools: Option<&PyValue>) -> Option<Option<ToolCall>> {
    let open = attr_function_open_at(content, 0)?;
    let params_text = match find_attr_function_span(content, &open) {
        Some((_, _, payload)) => payload,
        None => {
            let close = content.rfind(XML_FUNCTION_CLOSE)?;
            if close < open.end {
                return None;
            }
            content[open.end..close].to_owned()
        }
    };
    let arguments = coerced_arguments(iter_attr_xml_parameters(&params_text), &open.name, tools);
    Some(build_tool_call(&open.name, &arguments))
}

fn xml_glm_call(content: &str, tools: Option<&PyValue>) -> Option<ToolCall> {
    let arg_keys = findall_lazy(content, "<arg_key>", "</arg_key>", false);
    let arg_values = findall_lazy(content, "<arg_value>", "</arg_value>", true);
    if arg_keys.is_empty() {
        return None;
    }
    let first_key = content.find("<arg_key>")?;
    let func_name = py_strip(&content[..first_key]);
    let props = tool_param_properties(func_name, tools);
    let mut arguments = PyDict::new();
    for (key, val) in arg_keys.into_iter().zip(arg_values) {
        let value = coerce_param_value(val, key, &props, func_name);
        set_arg(&mut arguments, key, value);
    }
    build_tool_call(func_name, &PyValue::Dict(arguments))
}

/// `_parse_xml_tool_calls`: `<tool_call>` payloads in JSON, Qwen XML,
/// attribute or GLM form; `tools` declares parameter types for coercion.
pub fn parse_xml_tool_calls(text: &str, tools: Option<&PyValue>) -> ParseResult {
    let mut tool_calls = Vec::new();
    for payload in marker_payloads(text, XML_START, XML_END) {
        let content = py_strip(&payload);
        let built = if let Some((name, arguments)) = json_name_and_arguments(content, false) {
            build_from_value(&name, &arguments)
        } else if let Some(built) = xml_qwen_call(content, tools) {
            built
        } else if let Some(built) = xml_attribute_call(content, tools) {
            built
        } else {
            xml_glm_call(content, tools)
        };
        tool_calls.extend(built);
    }
    if tool_calls.is_empty() {
        return (text.to_owned(), None);
    }
    let cleaned = strip_marker_spans(text, XML_START, XML_END);
    (py_strip(&cleaned).to_owned(), Some(tool_calls))
}

// Each `open(.*?)</close>` match with `open` a regex with one name group:
// `(span_start, span_end, name, body)`, non-overlapping, left to right.
fn lazy_elements<'a>(
    text: &'a str,
    open: &Regex,
    close: &str,
) -> Vec<(usize, usize, &'a str, &'a str)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(caps) = open.captures_at(text, pos) else {
            break;
        };
        let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) else {
            break;
        };
        let Some(end) = find_from(text, close, whole.end()) else {
            break;
        };
        out.push((
            whole.start(),
            end + close.len(),
            name.as_str(),
            &text[whole.end()..end],
        ));
        pos = end + close.len();
    }
    out
}

// Non-overlapping `start(.*?)end` envelopes with `re.DOTALL`:
// `(span_start, span_end, body)`.
fn lazy_envelopes<'a>(text: &'a str, start: &str, end: &str) -> Vec<(usize, usize, &'a str)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(open) = find_from(text, start, pos) {
        let body = open + start.len();
        let Some(close) = find_from(text, end, body) else {
            break;
        };
        out.push((open, close + end.len(), &text[body..close]));
        pos = close + end.len();
    }
    out
}

fn remove_spans(text: &str, spans: &[(usize, usize)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for &(start, end) in spans {
        out.push_str(&text[last..start]);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

/// `_parse_namespaced_tool_calls`: `<ns:tool_call>` envelopes holding
/// `<invoke name="f"><parameter name="k">v</parameter></invoke>` elements.
pub fn parse_namespaced_tool_calls(
    text: &str,
    namespace: &str,
    tools: Option<&PyValue>,
) -> ParseResult {
    let (Some(invoke_re), Some(param_re)) = (INVOKE_OPEN_RE.as_ref(), PARAMETER_OPEN_RE.as_ref())
    else {
        return (text.to_owned(), None);
    };
    let tag_start = format!("<{namespace}:tool_call>");
    let tag_end = format!("</{namespace}:tool_call>");
    let envelopes = lazy_envelopes(text, &tag_start, &tag_end);
    let mut tool_calls = Vec::new();
    for &(_, _, body) in &envelopes {
        let content = py_strip(body);
        for (_, _, func_name, params_text) in lazy_elements(content, invoke_re, "</invoke>") {
            let params = lazy_elements(params_text, param_re, "</parameter>")
                .into_iter()
                .map(|(_, _, key, val)| (key.to_owned(), py_strip(val).to_owned()))
                .collect();
            let arguments = coerced_arguments(params, func_name, tools);
            tool_calls.extend(build_tool_call(func_name, &arguments));
        }
    }
    if tool_calls.is_empty() {
        return (text.to_owned(), None);
    }
    let spans: Vec<_> = envelopes.iter().map(|&(s, e, _)| (s, e)).collect();
    let cleaned = remove_spans(text, &spans);
    (py_strip(&cleaned).to_owned(), Some(tool_calls))
}

// `_ATTR_FUNCTION_OPEN_RE.search(text, from)`.
fn attr_function_open_search(text: &str, from: usize) -> Option<AttrOpen> {
    let caps = ATTR_FUNCTION_SEARCH_RE.as_ref()?.captures_at(text, from)?;
    let whole = caps.get(0)?;
    Some(AttrOpen {
        start: whole.start(),
        end: whole.end(),
        kind: caps.get(1)?.as_str().to_owned(),
        name: caps.get(2)?.as_str().to_owned(),
    })
}

/// `_parse_attribute_function_tool_calls`: wrapper-less
/// `<function name="f"><param name="k">v</param></function>` elements (and
/// `<invoke name="f">` with `bare_invoke`) whose name is a declared tool.
pub fn parse_attribute_function_tool_calls(
    text: &str,
    tools: Option<&PyValue>,
    bare_invoke: bool,
) -> ParseResult {
    if !tools.is_some_and(PyValue::truthy) {
        return (text.to_owned(), None);
    }
    let registered = extract_tool_names(tools);
    if registered.is_empty() {
        return (text.to_owned(), None);
    }
    let mut tool_calls = Vec::new();
    let mut spans = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let found = if bare_invoke {
            attr_element_open_search(text, pos)
        } else {
            attr_function_open_search(text, pos)
        };
        let Some(open) = found else {
            break;
        };
        if !registered.contains(&open.name) {
            pos = open.end;
            continue;
        }
        let Some((span_start, span_end, payload)) = find_attr_function_span(text, &open) else {
            pos = open.end;
            continue;
        };
        let arguments = coerced_arguments(iter_attr_xml_parameters(&payload), &open.name, tools);
        match build_tool_call(&open.name, &arguments) {
            Some(call) => {
                tool_calls.push(call);
                spans.push((span_start, span_end));
                pos = span_end;
            }
            None => pos = open.end,
        }
    }
    if tool_calls.is_empty() {
        return (text.to_owned(), None);
    }
    let cleaned = remove_spans(text, &spans);
    (py_strip(&cleaned).to_owned(), Some(tool_calls))
}

fn hermes_func_name(func: &Expr) -> Option<String> {
    match func {
        Expr::Name(id) => Some(id.clone()),
        attr @ Expr::Attribute(..) => unparse(attr).ok(),
        _ => None,
    }
}

// `ast.literal_eval(value)`, else the unparsed source; `None` when neither works.
fn hermes_value(value: &Expr) -> Option<PyValue> {
    match literal_eval_expr(value) {
        Ok(value) => Some(value),
        Err(_) => unparse(value).ok().map(PyValue::Str),
    }
}

// One Hermes `Call` candidate; `None` when it is not a usable call.
fn hermes_call(call: &Expr) -> Option<ToolCall> {
    let Expr::Call { func, keywords, .. } = call else {
        return None;
    };
    let func_name = hermes_func_name(func)?;
    let mut arguments = PyDict::new();
    for kw in keywords {
        let Some(key) = &kw.arg else {
            continue;
        };
        set_arg(&mut arguments, key, hermes_value(&kw.value)?);
    }
    build_tool_call(&func_name, &PyValue::Dict(arguments))
}

fn blank(out: &mut String, s: &str) {
    out.extend(std::iter::repeat_n(' ', s.len()));
}

// Python source with string bodies and comments blanked to spaces, so byte
// offsets are kept and only code is left for bracket and comma scanning; `None`
// for an unterminated string.
fn mask_python_strings(src: &str) -> Option<String> {
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while let Some(c) = src[i..].chars().next() {
        if c == '#' {
            let end = find_from(src, "\n", i).unwrap_or(src.len());
            blank(&mut out, &src[i..end]);
            i = end;
            continue;
        }
        if c != '\'' && c != '"' {
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        let triple: String = [c; 3].iter().collect();
        let delim = if src[i..].starts_with(&triple) {
            &src[i..i + 3]
        } else {
            &src[i..i + 1]
        };
        let body_start = i + delim.len();
        let mut j = body_start;
        while !src[j..].starts_with(delim) {
            let ch = src[j..].chars().next()?;
            if ch == '\n' && delim.len() == 1 {
                return None;
            }
            j += ch.len_utf8();
            if ch == '\\' {
                j += src[j..].chars().next()?.len_utf8();
            }
        }
        out.push_str(delim);
        blank(&mut out, &src[body_start..j]);
        out.push_str(delim);
        i = j + delim.len();
    }
    Some(out)
}

// Byte ranges of the comma-separated items at bracket depth 0 of masked
// source, where the commas of a lambda's parameter list do not separate; `None`
// when its brackets do not balance.
fn split_top_level(masked: &str) -> Option<Vec<(usize, usize)>> {
    let mut depth = 0usize;
    let mut start = 0;
    let mut lambda_params = false;
    let mut prev_word = false;
    let mut items = Vec::new();
    for (i, c) in masked.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ':' if depth == 0 => lambda_params = false,
            ',' if depth == 0 && !lambda_params => {
                items.push((start, i));
                start = i + 1;
            }
            'l' if depth == 0 && !prev_word && masked[i..].starts_with("lambda") => {
                lambda_params |= !masked[i + "lambda".len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word);
            }
            _ => {}
        }
        prev_word = is_word(c);
    }
    (depth == 0).then(|| {
        items.push((start, masked.len()));
        items
    })
}

// `NAME =` at the start of a masked argument, `NAME ==` included; group 1 is
// the name.
static HERMES_KEYWORD_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"^([\p{{L}}_]{RE_WORD}*){RE_SPACE}*=")).ok());

// `masked[start..end]` without surrounding whitespace, as a byte range. Masked
// text is `src` with string bodies and comments blanked to as many ASCII
// spaces, so bounds on char boundaries of `src` stay on them when stripped.
fn strip_bounds(masked: &str, start: usize, end: usize) -> (usize, usize) {
    let item = &masked[start..end];
    let lead = item.len() - py_lstrip(item).len();
    (start + lead, start + lead + py_strip(item).len())
}

// Part of a Hermes payload that `ast.parse` rejects, so Python keeps no call
// from the whole payload.
struct NotPython;

// The expression of `src`, `None` when it is valid Python outside the subset.
fn parse_in_payload(src: &str) -> Result<Option<Expr>, NotPython> {
    match parse_eval_classified(src) {
        Ok(expr) => Ok(Some(expr)),
        Err(ParseFailure::Unsupported(_)) => Ok(None),
        Err(ParseFailure::Invalid(_)) => Err(NotPython),
    }
}

// A Hermes call `name(args)` whose arguments use syntax outside the expression
// subset: such keyword values keep their source text, where Python stores
// `ast.unparse` of them. `Ok(None)` when it is not a usable call.
fn hermes_call_from_source(src: &str) -> Result<Option<ToolCall>, NotPython> {
    let masked = mask_python_strings(src).ok_or(NotPython)?;
    let Some(open) = masked.find('(') else {
        return Ok(None);
    };
    if !masked.ends_with(')') {
        return Ok(None);
    }
    let close = masked.len() - 1;
    // The element parse stopped at an unsupported construct, never at an
    // error before it, so a callee text that does not parse is not a name.
    let Some(func_name) = parse_eval_classified(&src[..open])
        .ok()
        .as_ref()
        .and_then(hermes_func_name)
    else {
        return Ok(None);
    };
    let Some(items) = split_top_level(&masked[open + 1..close]) else {
        return Ok(None);
    };
    let last = items.len() - 1;
    let sole = items.len() == 1;
    let mut seen_keyword = false;
    let mut seen_double_star = false;
    let mut arguments = PyDict::new();
    for (index, (start, end)) in items.into_iter().enumerate() {
        let (start, end) = strip_bounds(&masked, open + 1 + start, open + 1 + end);
        if start == end {
            if index == last {
                continue;
            }
            return Err(NotPython);
        }
        let item = &masked[start..end];
        let keyword = HERMES_KEYWORD_RE
            .as_ref()
            .and_then(|re| re.captures(item))
            .filter(|c| !item[c[0].len()..].starts_with('='));
        let Some(keyword) = keyword else {
            let stars = if item.starts_with("**") {
                2
            } else {
                usize::from(item.starts_with('*'))
            };
            let misplaced = match stars {
                0 => seen_keyword || seen_double_star,
                1 => seen_double_star,
                _ => false,
            };
            seen_double_star |= stars == 2;
            if misplaced {
                return Err(NotPython);
            }
            let (value_start, value_end) = strip_bounds(&masked, start + stars, end);
            let value_src = &src[value_start..value_end];
            if stars == 0 && sole {
                // A sole argument may be a bare generator, which parses as
                // the comprehension of a one-element list.
                parse_in_payload(&format!("[{value_src}]"))?;
            } else if stars > 0 || !named_expression(value_src)? {
                parse_in_payload(value_src)?;
            }
            continue;
        };
        let key = &keyword[1];
        if !matches!(parse_in_payload(key)?, Some(Expr::Name(_))) {
            return Err(NotPython);
        }
        seen_keyword = true;
        let (value_start, value_end) = strip_bounds(&masked, start + keyword[0].len(), end);
        let value_src = &src[value_start..value_end];
        let value = match parse_in_payload(value_src)? {
            Some(expr) => match hermes_value(&expr) {
                Some(value) => value,
                None => return Ok(None),
            },
            None => PyValue::Str(value_src.to_owned()),
        };
        set_arg(&mut arguments, key, value);
    }
    Ok(build_tool_call(&func_name, &PyValue::Dict(arguments)))
}

// One element of a Hermes payload: parsed as an expression, else as a call
// whose arguments may use syntax outside the subset.
fn hermes_element(src: &str) -> Result<Option<ToolCall>, NotPython> {
    match parse_eval_classified(src) {
        Ok(expr) => Ok(hermes_call(&expr)),
        Err(ParseFailure::Unsupported(_)) => hermes_call_from_source(src),
        Err(ParseFailure::Invalid(_)) => Err(NotPython),
    }
}

// Whether `src` is a `NAME := value` named expression, checking the value.
fn named_expression(src: &str) -> Result<bool, NotPython> {
    let Some((target, value)) = src.split_once(":=") else {
        return Ok(false);
    };
    if !matches!(parse_eval(target), Ok(Expr::Name(_))) {
        return Ok(false);
    }
    parse_in_payload(py_lstrip(value))?;
    Ok(true)
}

// One item of a `[...]` payload, where `*value` and `NAME := value` are
// elements that are not calls.
fn hermes_list_element(src: &str) -> Result<Option<ToolCall>, NotPython> {
    if let Some(value) = src.strip_prefix('*') {
        parse_in_payload(py_lstrip(value))?;
        return Ok(None);
    }
    if named_expression(src)? {
        return Ok(None);
    }
    hermes_element(src)
}

// The calls of a payload that stopped parsing at syntax outside the subset:
// each element of a `[...]` list on its own, so such an element keeps its
// call; an element that is not Python drops every call, as in Python.
fn hermes_fallback(content: &str) -> Vec<ToolCall> {
    let Some(masked) = mask_python_strings(content) else {
        return Vec::new();
    };
    let inner = masked
        .strip_prefix('[')
        .and_then(|m| m.strip_suffix(']'))
        .and_then(split_top_level);
    let calls: Result<Vec<Option<ToolCall>>, NotPython> = match inner {
        Some(items) => {
            let last = items.len() - 1;
            items
                .into_iter()
                .enumerate()
                .map(|(index, (start, end))| {
                    let (start, end) = strip_bounds(&masked, start + 1, end + 1);
                    match (start == end, index == last) {
                        (true, true) => Ok(None),
                        (true, false) => Err(NotPython),
                        (false, _) => hermes_list_element(&content[start..end]),
                    }
                })
                .collect()
        }
        None => hermes_element(content).map(|call| vec![call]),
    };
    calls.map_or_else(
        |NotPython| Vec::new(),
        |calls| calls.into_iter().flatten().collect(),
    )
}

/// `_parse_hermes_tool_calls`: `<|tool_call_start|>` payloads holding a JSON
/// object or Python-style `[f(a=1), g(b=2)]` calls.
pub fn parse_hermes_tool_calls(text: &str) -> ParseResult {
    let mut tool_calls = Vec::new();
    for payload in marker_payloads(text, HERMES_START, HERMES_END) {
        let content = py_strip(&payload);
        if let Some((name, arguments)) = json_name_and_arguments(content, true)
            && name.truthy()
        {
            tool_calls.extend(build_from_value(&name, &arguments));
            continue;
        }
        match &parse_eval_classified(content) {
            Ok(Expr::List(elts)) => tool_calls.extend(elts.iter().filter_map(hermes_call)),
            Ok(other) => tool_calls.extend(hermes_call(other)),
            Err(ParseFailure::Unsupported(_)) => tool_calls.extend(hermes_fallback(content)),
            Err(ParseFailure::Invalid(_)) => {}
        }
    }
    if tool_calls.is_empty() {
        return (text.to_owned(), None);
    }
    let cleaned = strip_marker_spans(text, HERMES_START, HERMES_END);
    (py_strip(&cleaned).to_owned(), Some(tool_calls))
}

// Match `\[(?:Calling tool|Tool call):\s*([A-Za-z_][\w.-]*)` at `at`: the
// name and the offset just past it.
fn bracket_head(text: &str, at: usize) -> Option<(&str, usize)> {
    let rest = &text[at..];
    let prefix = BRACKET_PREFIXES.iter().find(|p| rest.starts_with(**p))?;
    let after = rest[prefix.len()..].trim_start_matches(is_space);
    let first = after.chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let name_len: usize = after
        .chars()
        .take_while(|&c| is_word(c) || c == '.' || c == '-')
        .map(char::len_utf8)
        .sum();
    let name_start = text.len() - after.len();
    Some((
        &text[name_start..name_start + name_len],
        name_start + name_len,
    ))
}

// `pattern_with_args` at `at`: `(name, args_str, match_end)`.
fn bracket_with_args(text: &str, at: usize) -> Option<(&str, &str, usize)> {
    let (name, after_name) = bracket_head(text, at)?;
    if !text[after_name..].starts_with("({") {
        return None;
    }
    let args_start = after_name + 1;
    let close = find_from(text, "})]", args_start + 1)?;
    Some((name, &text[args_start..=close], close + "})]".len()))
}

// `pattern_no_args` at `at`: `(name, match_end)`.
fn bracket_no_args(text: &str, at: usize) -> Option<(&str, usize)> {
    let (name, after_name) = bracket_head(text, at)?;
    text[after_name..]
        .starts_with(']')
        .then_some((name, after_name + 1))
}

// `re.finditer` for a bracket pattern: `(start, end, captures)` of each
// non-overlapping match.
fn bracket_matches<'a, T>(
    text: &'a str,
    try_at: impl Fn(&'a str, usize) -> Option<(T, usize)>,
) -> Vec<(usize, usize, T)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(at) = find_from(text, "[", pos) {
        match try_at(text, at) {
            Some((found, end)) => {
                out.push((at, end, found));
                pos = end;
            }
            None => pos = at + 1,
        }
    }
    out
}

fn with_args_matches(text: &str) -> Vec<(usize, usize, (&str, &str))> {
    bracket_matches(text, |t, at| {
        bracket_with_args(t, at).map(|(name, args, end)| ((name, args), end))
    })
}

fn no_args_matches(text: &str) -> Vec<(usize, usize, &str)> {
    bracket_matches(text, bracket_no_args)
}

fn match_spans<T>(matches: &[(usize, usize, T)]) -> Vec<(usize, usize)> {
    matches.iter().map(|&(s, e, _)| (s, e)).collect()
}

/// `_parse_bracket_tool_calls`: `[Calling tool: f({...})]` and
/// `[Tool call: f]` text forms.
pub fn parse_bracket_tool_calls(text: &str) -> ParseResult {
    let mut tool_calls = Vec::new();
    let with_args = with_args_matches(text);
    let mut matched_spans = match_spans(&with_args);
    for &(_, _, (name, args_str)) in &with_args {
        let arguments = match loads(args_str, true) {
            Ok(value) => value,
            Err(e) if e.kind == PyErrKind::RecursionError => continue,
            Err(_) => {
                let mut raw = PyDict::new();
                set_arg(&mut raw, "raw", PyValue::Str(args_str.to_owned()));
                PyValue::Dict(raw)
            }
        };
        tool_calls.extend(build_tool_call(name, &arguments));
    }
    for (start, end, name) in no_args_matches(text) {
        if matched_spans.iter().any(|&(s, e)| s <= start && start < e) {
            continue;
        }
        tool_calls.push(ToolCall {
            name: name.to_owned(),
            arguments: "{}".to_owned(),
        });
        matched_spans.push((start, end));
    }
    if tool_calls.is_empty() {
        return (text.to_owned(), None);
    }
    let cleaned = remove_spans(text, &match_spans(&with_args));
    let cleaned = remove_spans(&cleaned, &match_spans(&no_args_matches(&cleaned)));
    (py_strip(&cleaned).to_owned(), Some(tool_calls))
}
