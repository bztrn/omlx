// SPDX-License-Identifier: Apache-2.0
//! Gemma 4 argument transcoding and fallback parsing, namespaced name remap and K2 groups.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::{Captures, Regex};

use super::coerce::build_tool_call;
use super::{ExternalParsers, ParseResult, ToolCall, extract_tool_names};
use crate::py::json::loads;
use crate::py::text::{is_space, py_rstrip, py_strip};
use crate::py::{PyDict, PyErr, PyErrKind, PyValue};

/// Gemma 4's string delimiter.
pub const GEMMA4_STR_DELIM: &str = "<|\"|>";
/// Longest argument text (in chars) the transcoder and the span scan accept.
pub const GEMMA4_MAX_ARGS_LEN: usize = 262_144;
/// Deepest container nesting the transcoder accepts.
pub const GEMMA4_MAX_DEPTH: usize = 64;

const DELIM: [char; 5] = ['<', '|', '"', '|', '>'];
const DELIM_LEN: usize = DELIM.len();

// `_Gemma4ArgsTooComplexError` kept apart from ordinary failures inside this module.
enum ArgsErr {
    TooComplex(&'static str),
    Py(PyErr),
}

impl From<PyErr> for ArgsErr {
    fn from(e: PyErr) -> Self {
        ArgsErr::Py(e)
    }
}

fn value_error(msg: &str) -> ArgsErr {
    ArgsErr::Py(PyErr::new(PyErrKind::ValueError, msg))
}

fn is_deep_nest(e: &PyErr) -> bool {
    matches!(e.kind, PyErrKind::RecursionError | PyErrKind::SyntaxError)
}

fn cached(cell: &'static OnceLock<Option<Regex>>, pattern: &str) -> Option<&'static Regex> {
    cell.get_or_init(|| Regex::new(pattern).ok()).as_ref()
}

fn delim_at(s: &[char], i: usize) -> bool {
    s.get(i..i + DELIM_LEN) == Some(&DELIM[..])
}

fn find_delim(s: &[char], from: usize) -> Option<usize> {
    (from..s.len().saturating_sub(DELIM_LEN - 1)).find(|&i| delim_at(s, i))
}

fn close_char(open: char) -> char {
    match open {
        '{' => '}',
        '[' => ']',
        _ => ')',
    }
}

// `json.dumps(s)` with the default `ensure_ascii=True`.
fn dumps_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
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
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

// `_squote_close_positions`: indexes of single quotes whose next non-space char is
// `,`, `}`, `]`, `)` or the end.
fn squote_close_positions(s: &[char]) -> Vec<usize> {
    let mut closes = Vec::new();
    let mut next_sig: Option<char> = None;
    for (idx, &ch) in s.iter().enumerate().rev() {
        if ch == '\'' && next_sig.is_none_or(|c| ",}])".contains(c)) {
            closes.push(idx);
        }
        if !is_space(ch) {
            next_sig = Some(ch);
        }
    }
    closes.reverse();
    closes
}

// First close position strictly after `i` (`bisect_right`).
fn squote_close_after(closes: &[usize], i: usize) -> Option<usize> {
    closes.get(closes.partition_point(|&c| c <= i)).copied()
}

// `_scan_gemma4_args_span`: end (exclusive) of the balanced span opened at `open_idx`.
fn scan_gemma4_args_span(
    text: &[char],
    open_idx: usize,
    squote_closes: &[usize],
    open_ch: char,
    close_ch: char,
) -> Option<usize> {
    let mut depth: i64 = 0;
    let mut last_sig: Option<char> = None;
    let mut i = open_idx;
    let limit = text.len().min(open_idx + GEMMA4_MAX_ARGS_LEN);
    while i < limit {
        if delim_at(text, i) {
            i = find_delim(text, i + DELIM_LEN)? + DELIM_LEN;
            last_sig = Some('"');
            continue;
        }
        let ch = text[i];
        if ch == '"' {
            let mut j = i + 1;
            loop {
                if j >= limit {
                    return None;
                }
                if text[j] == '\\' {
                    j += 2;
                    continue;
                }
                if text[j] == '"' {
                    break;
                }
                j += 1;
            }
            i = j + 1;
            last_sig = Some('"');
            continue;
        }
        if ch == '\''
            && last_sig.is_none_or(|c| ":=,[".contains(c))
            && let Some(close) = squote_close_after(squote_closes, i)
        {
            i = close + 1;
            last_sig = Some('\'');
            continue;
        }
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        if !is_space(ch) {
            last_sig = Some(ch);
        }
        i += 1;
    }
    None
}

/// `_gemma4_args_to_json_robust`: the strict transcoder, then the legacy parser for the
/// input it rejects. A breached length or depth bound fails without the legacy retry.
/// The legacy parser returns whatever JSON value it decodes, so `Ok` is a dict for every
/// input that starts with `{` or `(` but may be another value otherwise, as in Python.
pub fn gemma4_args_to_json_robust(args_str: &str) -> Result<PyValue, PyErr> {
    const NESTED: &str = "Gemma 4 args nested too deeply to decode";
    let too_complex = |msg: &str| PyErr::new(PyErrKind::ValueError, msg);
    match gemma4_transcode_to_json(args_str) {
        Ok(v) => Ok(v),
        Err(ArgsErr::TooComplex(msg)) => Err(too_complex(msg)),
        Err(ArgsErr::Py(e)) if is_deep_nest(&e) => Err(too_complex(NESTED)),
        Err(ArgsErr::Py(e)) if e.kind == PyErrKind::ValueError => {
            gemma4_args_to_json_legacy(args_str).map_err(|e| {
                if is_deep_nest(&e) {
                    too_complex(NESTED)
                } else {
                    e
                }
            })
        }
        Err(ArgsErr::Py(e)) => Err(e),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Object,
    Key,
    Value,
    Delim,
}

struct Transcoder<'a> {
    s: &'a [char],
    closes: Vec<usize>,
}

impl Transcoder<'_> {
    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.s.len() && is_space(self.s[i]) {
            i += 1;
        }
        i
    }

    fn text(&self, from: usize, to: usize) -> String {
        self.s[from..to].iter().collect()
    }

    // A `<|"|>`- or single-quoted string at `i`: its content and the index past it.
    fn read_marked_string(&self, i: usize) -> Result<Option<(String, usize)>, ArgsErr> {
        if delim_at(self.s, i) {
            let close = find_delim(self.s, i + DELIM_LEN)
                .ok_or_else(|| value_error("unterminated Gemma 4 string"))?;
            return Ok(Some((self.text(i + DELIM_LEN, close), close + DELIM_LEN)));
        }
        if self.s[i] == '\''
            && let Some(close) = squote_close_after(&self.closes, i)
        {
            return Ok(Some((self.text(i + 1, close), close + 1)));
        }
        Ok(None)
    }

    // A double-quoted JSON string token at `i`, verbatim.
    fn read_json_string(&self, i: usize) -> Result<(String, usize), ArgsErr> {
        let mut j = i + 1;
        while j < self.s.len() {
            if self.s[j] == '\\' {
                j += 2;
                continue;
            }
            if self.s[j] == '"' {
                return Ok((self.text(i, j + 1), j + 1));
            }
            j += 1;
        }
        Err(value_error("unterminated double-quoted string"))
    }
}

// JSON text under construction; remembers whether the last fragment was `", "`.
struct Out {
    text: String,
    after_comma: bool,
}

impl Out {
    fn push(&mut self, fragment: &str) {
        self.text.push_str(fragment);
        self.after_comma = fragment == ", ";
    }

    fn drop_trailing_comma(&mut self) {
        if self.after_comma {
            self.text.truncate(self.text.len() - 2);
            self.after_comma = false;
        }
    }
}

// `_gemma4_transcode_to_json`: a single-pass transcode to JSON text, then one `json.loads`.
fn gemma4_transcode_to_json(args_str: &str) -> Result<PyValue, ArgsErr> {
    let chars: Vec<char> = args_str.chars().collect();
    if chars.len() > GEMMA4_MAX_ARGS_LEN {
        return Err(ArgsErr::TooComplex("Gemma 4 args too large to parse"));
    }
    let t = Transcoder {
        closes: squote_close_positions(&chars),
        s: &chars,
    };
    let s = &chars;
    let n = s.len();
    let mut out = Out {
        text: String::new(),
        after_comma: false,
    };
    let mut stack: Vec<char> = Vec::new();
    let mut expect = Expect::Object;
    let mut i = 0;
    loop {
        i = t.skip_ws(i);
        match expect {
            Expect::Object => {
                if i >= n || !"{(".contains(s[i]) {
                    return Err(value_error("Gemma 4 args must start with '{' or '('"));
                }
                out.push("{");
                stack.push(s[i]);
                i += 1;
                expect = Expect::Key;
            }
            Expect::Key => {
                if i >= n {
                    return Err(value_error("unterminated object"));
                }
                let top = stack.last().copied().unwrap_or('{');
                if s[i] == close_char(top) {
                    out.drop_trailing_comma();
                    out.push("}");
                    stack.pop();
                    i += 1;
                    expect = Expect::Delim;
                    continue;
                }
                let key = if s[i] == '"' {
                    let (tok, next) = t.read_json_string(i)?;
                    i = next;
                    match &mut loads(&tok, true)? {
                        PyValue::Str(k) => std::mem::take(k),
                        _ => return Err(value_error("malformed object key")),
                    }
                } else if let Some((k, next)) = t.read_marked_string(i)? {
                    i = next;
                    k
                } else {
                    let mut j = i;
                    while j < n && !":=,{}[]'\"".contains(s[j]) {
                        j += 1;
                    }
                    let key = py_strip(&t.text(i, j)).to_string();
                    if key.is_empty() {
                        return Err(value_error("malformed object key"));
                    }
                    i = j;
                    key
                };
                i = t.skip_ws(i);
                if i >= n || !":=".contains(s[i]) {
                    return Err(value_error("expected ':' or '=' after object key"));
                }
                out.push(&dumps_ascii(&key));
                out.push(": ");
                i += 1;
                expect = Expect::Value;
            }
            Expect::Value => {
                if i >= n {
                    return Err(value_error("unterminated value"));
                }
                let ch = s[i];
                if ch == '{' || ch == '[' {
                    if stack.len() >= GEMMA4_MAX_DEPTH {
                        return Err(ArgsErr::TooComplex("Gemma 4 args nested too deeply"));
                    }
                    out.push(if ch == '{' { "{" } else { "[" });
                    stack.push(ch);
                    i += 1;
                    expect = if ch == '{' {
                        Expect::Key
                    } else {
                        Expect::Value
                    };
                    continue;
                }
                if ch == ']' && stack.last() == Some(&'[') {
                    out.drop_trailing_comma();
                    out.push("]");
                    stack.pop();
                    i += 1;
                    expect = Expect::Delim;
                    continue;
                }
                if ch == '"' {
                    let (tok, next) = t.read_json_string(i)?;
                    out.push(&tok);
                    i = next;
                    expect = Expect::Delim;
                    continue;
                }
                if let Some((content, next)) = t.read_marked_string(i)? {
                    out.push(&dumps_ascii(&content));
                    i = next;
                    expect = Expect::Delim;
                    continue;
                }
                let stops = if stack.contains(&'(') { ",)}]" } else { ",}]" };
                let mut j = i;
                while j < n && !stops.contains(s[j]) {
                    j += 1;
                }
                let value = py_strip(&t.text(i, j)).to_string();
                i = j;
                if value.is_empty() {
                    return Err(value_error("empty value"));
                }
                let low = value.to_lowercase();
                if matches!(low.as_str(), "true" | "false" | "null") {
                    out.push(&low);
                } else if loads(&value, true).is_ok() {
                    out.push(&value);
                } else {
                    out.push(&dumps_ascii(&value));
                }
                expect = Expect::Delim;
            }
            Expect::Delim => {
                let Some(&top) = stack.last() else {
                    if i < n {
                        return Err(value_error("trailing data after args object"));
                    }
                    break;
                };
                if i >= n {
                    return Err(value_error("unterminated args"));
                }
                let ch = s[i];
                if ch == ',' {
                    out.push(", ");
                    i += 1;
                    expect = if top == '[' {
                        Expect::Value
                    } else {
                        Expect::Key
                    };
                } else if top != '[' && ch == close_char(top) {
                    out.push("}");
                    stack.pop();
                    i += 1;
                } else if ch == ']' && top == '[' {
                    out.push("]");
                    stack.pop();
                    i += 1;
                } else {
                    return Err(value_error("malformed args structure"));
                }
            }
        }
    }
    match loads(&out.text, true)? {
        v @ PyValue::Dict(_) => Ok(v),
        _ => Err(value_error("Gemma 4 args did not parse to an object")),
    }
}

// Step 2 of the legacy parser: `regex.sub(r"(?<=[{,])\s*(\w+)\s*:", r' "\1":', text)`.
fn quote_bare_keys(text: &str) -> String {
    static KEY: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(key) = cached(&KEY, r"^\s*(\w+)\s*:") else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut prev: Option<char> = None;
    for (p, c) in text.char_indices() {
        if p >= copied
            && matches!(prev, Some('{' | ','))
            && let Some(caps) = key.captures(&text[p..])
            && let (Some(whole), Some(name)) = (caps.get(0), caps.get(1))
        {
            out.push_str(&text[copied..p]);
            out.push_str(" \"");
            out.push_str(name.as_str());
            out.push_str("\":");
            copied = p + whole.end();
        }
        prev = Some(c);
    }
    out.push_str(&text[copied..]);
    out
}

// `_gemma4_args_to_json_legacy`: the placeholder and key-anchored recovery parser.
fn gemma4_args_to_json_legacy(args_str: &str) -> Result<PyValue, PyErr> {
    static STRING: OnceLock<Option<Regex>> = OnceLock::new();
    static BARE: OnceLock<Option<Regex>> = OnceLock::new();
    static QUOTED_KEY: OnceLock<Option<Regex>> = OnceLock::new();
    let internal = || PyErr::new(PyErrKind::ValueError, "Gemma 4 legacy pattern unavailable");
    let string_re = cached(&STRING, r#"(?s)<\|"\|>(.*?)<\|"\|>"#).ok_or_else(internal)?;
    let bare_re = cached(&BARE, r#"(:\s*)([^",\[\]{}\s][^,}]*?)(\s*[,}])"#).ok_or_else(internal)?;
    let key_re = cached(&QUOTED_KEY, r#""([A-Za-z_]\w*)"\s*:"#).ok_or_else(internal)?;

    let mut strings: Vec<String> = Vec::new();
    let text = string_re.replace_all(args_str, |caps: &Captures| {
        strings.push(caps.get(1).map_or("", |m| m.as_str()).to_string());
        format!("\x00{}\x00", strings.len() - 1)
    });
    let mut text = quote_bare_keys(&text);
    for (i, s) in strings.iter().enumerate() {
        text = text.replace(&format!("\x00{i}\x00"), &dumps_ascii(s));
    }

    if let Ok(v) = loads(&text, true) {
        return Ok(v);
    }

    let pre_quote_text = text;
    let quoted = bare_re.replace_all(&pre_quote_text, |caps: &Captures| {
        let raw = caps.get(2).map_or("", |m| m.as_str());
        let value = py_strip(raw);
        let suffix = caps.get(3).map_or("", |m| m.as_str());
        let low = value.to_lowercase();
        if matches!(low.as_str(), "true" | "false" | "null") || loads(value, true).is_ok() {
            format!(": {value}{suffix}")
        } else {
            format!(": {}{suffix}", dumps_ascii(value))
        }
    });
    let step5_err = match loads(&quoted, true) {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };

    let mut inner = py_strip(&pre_quote_text);
    if inner.starts_with('{') && inner.ends_with('}') {
        inner = &inner[1..inner.len() - 1];
    }
    let keys: Vec<Captures> = key_re.captures_iter(inner).collect();
    if keys.is_empty() {
        return Err(step5_err);
    }
    let mut result = PyDict::new();
    for (i, km) in keys.iter().enumerate() {
        let (Some(whole), Some(name)) = (km.get(0), km.get(1)) else {
            continue;
        };
        let next = keys.get(i + 1).and_then(|k| k.get(0));
        let value_end = next.map_or(inner.len(), |m| m.start());
        let mut raw_value = py_strip(&inner[whole.end()..value_end]);
        if next.is_some() {
            raw_value = py_rstrip(py_rstrip(raw_value).trim_end_matches(','));
        }
        let value = loads(raw_value, true).unwrap_or_else(|_| PyValue::Str(raw_value.to_string()));
        result.insert(PyValue::Str(name.as_str().to_string()), value)?;
    }
    Ok(PyValue::Dict(result))
}

fn call_head_regexes() -> Option<(&'static Regex, &'static Regex)> {
    static CURLY: OnceLock<Option<Regex>> = OnceLock::new();
    static PAREN: OnceLock<Option<Regex>> = OnceLock::new();
    Some((
        cached(&CURLY, r"(?:call)?:?([\w.-]+(?::[\w.-]+)*)\{")?,
        cached(&PAREN, r"(?:call)?:?([\w.-]+(?::[\w.-]+)*)\(")?,
    ))
}

/// `_parse_gemma4_tool_call_fallback`: one `{"name", "arguments"}` dict, or a list of them
/// when there are several. `ValueError` when no call parses.
pub fn parse_gemma4_tool_call_fallback(text: &str) -> Result<PyValue, PyErr> {
    let no_call = || {
        PyErr::new(
            PyErrKind::ValueError,
            "No function call found in Gemma 4 format",
        )
    };
    let (curly, paren) = call_head_regexes().ok_or_else(no_call)?;
    let char_starts: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
    let to_char = |byte: usize| char_starts.partition_point(|&b| b < byte);
    let chars: Vec<char> = text.chars().collect();
    let squote_closes = squote_close_positions(&chars);

    // (start, end, name, open, close) in chars; the stable sort keeps curly heads first.
    let mut heads: Vec<(usize, usize, &str, char, char)> = Vec::new();
    for (re, open, close) in [(curly, '{', '}'), (paren, '(', ')')] {
        for caps in re.captures_iter(text) {
            if let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) {
                heads.push((
                    to_char(whole.start()),
                    to_char(whole.end()),
                    name.as_str(),
                    open,
                    close,
                ));
            }
        }
    }
    heads.sort_by_key(|h| h.0);

    let mut results: Vec<PyValue> = Vec::new();
    let mut consumed_until = 0;
    for (start, end_of_head, name, open_ch, close_ch) in heads {
        if start < consumed_until {
            continue;
        }
        let open_idx = end_of_head - 1;
        let Some(end) = scan_gemma4_args_span(&chars, open_idx, &squote_closes, open_ch, close_ch)
        else {
            continue;
        };
        let args_str: String = chars[open_idx..end].iter().collect();
        let Ok(arguments @ PyValue::Dict(_)) = gemma4_args_to_json_robust(&args_str) else {
            continue;
        };
        let mut call = PyDict::new();
        call.insert(PyValue::Str("name".into()), PyValue::Str(name.to_string()))?;
        call.insert(PyValue::Str("arguments".into()), arguments)?;
        results.push(PyValue::Dict(call));
        consumed_until = end;
    }
    match results.len() {
        0 => Err(no_call()),
        1 => Ok(results.remove(0)),
        _ => Ok(PyValue::List(results)),
    }
}

/// `_remap_tool_call_names`: renames a namespaced call (`ns:tool`) to the one declared tool
/// that is a `:`-aligned suffix of it, when its own name is not declared.
pub fn remap_tool_call_names(tool_calls: &mut [ToolCall], tools: Option<&PyValue>) {
    if tool_calls.is_empty() || !tools.is_some_and(PyValue::truthy) {
        return;
    }
    let valid_names = extract_tool_names(tools);
    if valid_names.is_empty() {
        return;
    }
    for tc in tool_calls.iter_mut() {
        let name = &tc.name;
        if name.is_empty() || valid_names.contains(name) || !name.contains(':') {
            continue;
        }
        let parts: Vec<&str> = name.split(':').collect();
        let candidates: BTreeSet<String> = (1..parts.len())
            .map(|i| parts[i..].join(":"))
            .filter(|suffix| valid_names.contains(suffix))
            .collect();
        if candidates.len() == 1
            && let Some(target) = candidates.into_iter().next()
        {
            tc.name = target;
        }
    }
}

/// `_parse_k2_tool_calls`: K2 Horizon tool groups through the external parser. Any failure,
/// a malformed result or a call that cannot be built keeps the whole text with no calls.
pub fn parse_k2_tool_calls(
    text: &str,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
) -> ParseResult {
    k2_calls(text, tools, external).unwrap_or_else(|| (text.to_string(), None))
}

fn k2_calls(
    text: &str,
    tools: Option<&PyValue>,
    external: &dyn ExternalParsers,
) -> Option<ParseResult> {
    let groups = external.k2_groups(text, tools).ok()?;
    let (PyValue::List(pair) | PyValue::Tuple(pair)) = &groups else {
        return None;
    };
    let [PyValue::Str(cleaned), parsed] = pair.as_slice() else {
        return None;
    };
    let calls: &[PyValue] = match parsed {
        PyValue::List(items) | PyValue::Tuple(items) => items,
        PyValue::Str(s) if s.is_empty() => &[],
        PyValue::Dict(d) if d.is_empty() => &[],
        _ => return None,
    };
    let mut tool_calls = Vec::with_capacity(calls.len());
    for call in calls {
        let call = call.as_dict()?;
        let (PyValue::Str(name), arguments) = (call.get_str("name")?, call.get_str("arguments")?)
        else {
            return None;
        };
        tool_calls.push(build_tool_call(name, arguments)?);
    }
    Some((
        cleaned.clone(),
        (!tool_calls.is_empty()).then_some(tool_calls),
    ))
}
