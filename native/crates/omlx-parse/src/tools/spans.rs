// SPDX-License-Identifier: Apache-2.0
//! Tool-call span scanners: JSON value ends, Qwen XML function boundaries,
//! wrapper-less call recovery, attribute-style elements and marker spans.
//!
//! Every offset is a byte offset into `text` unless a function says chars.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::py::json::raw_decode;
use crate::py::text::{RE_SPACE, char_to_byte, is_space, is_word, py_strip};

/// Open of a Qwen XML function call.
pub const XML_FUNCTION_OPEN: &str = "<function=";
/// Close of a Qwen XML function call.
pub const XML_FUNCTION_CLOSE: &str = "</function>";
/// Open of a Qwen XML parameter.
pub const XML_PARAMETER_OPEN: &str = "<parameter=";
/// Close of a Qwen XML parameter.
pub const XML_PARAMETER_CLOSE: &str = "</parameter>";
/// Loose closes a one-shot scan looks past before settling for the first one.
pub const XML_LOOSE_CLOSE_LOOKAHEAD: usize = 8;
/// Longest JSON value, in chars, that boundary detection measures.
pub const MAX_BOUNDARY_SCAN: usize = 262_144;

const TAIL_CHARS: usize = 12;

fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static QWEN_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"<tool_call>|<function=[^\s\x1c-\x1f>]+>"));
static XML_PARAMETER_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"<parameter=([\p{L}\p{N}_.\-]+)>"));
static ATTR_FUNCTION_OPEN_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile(&format!(
        r#"^<(function){RE_SPACE}+name="([^"]+)"{RE_SPACE}*>"#
    ))
});
static ATTR_ELEMENT_OPEN_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile(&format!(
        r#"<(function|invoke){RE_SPACE}+name="([^"]+)"{RE_SPACE}*>"#
    ))
});

/// A trailing window of at most twelve chars (`len("</parameter>")`).
#[derive(Clone, Debug, Default)]
struct Tail(String);

impl Tail {
    fn push(&mut self, ch: char) {
        self.0.push(ch);
        if self.0.chars().count() > TAIL_CHARS {
            let first = self.0.chars().next().map_or(0, char::len_utf8);
            self.0.drain(..first);
        }
    }

    fn ends_with(&self, s: &str) -> bool {
        self.0.ends_with(s)
    }
}

/// Incrementally locates a Qwen function close outside its parameter values
/// (`_XmlFunctionBoundary`).
#[derive(Clone, Debug)]
pub struct XmlFunctionBoundary {
    /// The first close that passes every test but parameter depth.
    pub loose_end: Option<usize>,
    /// Byte offset just past the last character examined.
    pub scanned: usize,
    tail: Tail,
    nonspace_tail: Tail,
    header: bool,
    empty: bool,
    candidate: bool,
    depth: usize,
    loose_lookahead: Option<usize>,
    loose_seen: usize,
}

impl XmlFunctionBoundary {
    /// A scanner positioned just after `<function=`.
    pub fn new(loose_lookahead: Option<usize>) -> Self {
        Self {
            loose_end: None,
            scanned: 0,
            tail: Tail::default(),
            nonspace_tail: Tail::default(),
            header: true,
            empty: false,
            candidate: false,
            depth: 0,
            loose_lookahead,
            loose_seen: 0,
        }
    }

    /// Scan `text` from `start`; returns the offset just past the first
    /// depth-0 close, or `None`.
    pub fn feed(&mut self, text: &str, start: usize) -> Option<usize> {
        let Some(rest) = text.get(start..) else {
            self.scanned = text.len();
            return None;
        };
        for (off, ch) in rest.char_indices() {
            let next = start + off + ch.len_utf8();
            let space = is_space(ch);
            if ch == '<' {
                self.candidate = self.empty || self.nonspace_tail.ends_with(XML_PARAMETER_CLOSE);
            }
            if self.header {
                if ch == '>' {
                    self.header = false;
                    self.empty = true;
                }
            } else if !space {
                self.empty = false;
            }
            self.tail.push(ch);
            if !space {
                self.nonspace_tail.push(ch);
            }
            if !self.header {
                if self.tail.ends_with(XML_PARAMETER_OPEN) {
                    self.depth += 1;
                } else if self.tail.ends_with(XML_PARAMETER_CLOSE) {
                    self.depth = self.depth.saturating_sub(1);
                } else if self.depth == 0 && self.tail.ends_with(XML_FUNCTION_OPEN) {
                    self.header = true;
                }
            }
            if self.candidate && self.tail.ends_with(XML_FUNCTION_CLOSE) {
                if self.depth == 0 {
                    self.scanned = next;
                    return Some(next);
                }
                if self.loose_end.is_none() {
                    self.loose_end = Some(next);
                } else if let Some(limit) = self.loose_lookahead {
                    self.loose_seen += 1;
                    if self.loose_seen >= limit {
                        self.scanned = next;
                        return None;
                    }
                }
            }
        }
        self.scanned = text.len();
        None
    }
}

/// A `<function name="x">` or `<invoke name="x">` open tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrOpen {
    pub start: usize,
    pub end: usize,
    pub kind: String,
    pub name: String,
}

fn attr_open(caps: &Captures<'_>, offset: usize) -> Option<AttrOpen> {
    let whole = caps.get(0)?;
    Some(AttrOpen {
        start: offset + whole.start(),
        end: offset + whole.end(),
        kind: caps.get(1)?.as_str().to_owned(),
        name: caps.get(2)?.as_str().to_owned(),
    })
}

/// `_ATTR_FUNCTION_OPEN_RE.match(text, idx)`.
pub fn attr_function_open_at(text: &str, idx: usize) -> Option<AttrOpen> {
    let re = ATTR_FUNCTION_OPEN_RE.as_ref()?;
    let rest = text.get(idx..)?;
    attr_open(&re.captures(rest)?, idx)
}

/// `_ATTR_ELEMENT_OPEN_RE.search(text, from)`.
pub fn attr_element_open_search(text: &str, from: usize) -> Option<AttrOpen> {
    let re = ATTR_ELEMENT_OPEN_RE.as_ref()?;
    if from > text.len() {
        return None;
    }
    attr_open(&re.captures_at(text, from)?, 0)
}

/// `_json_value_end` on char indexes: the char index just past the complete
/// JSON object or array beginning at or after `start`.
pub fn json_value_end(text: &str, start: usize) -> Option<usize> {
    let byte_start = char_to_byte(text, start);
    let end = json_value_end_bytes(text, byte_start)?;
    Some(text.get(..end)?.chars().count())
}

/// `len(text) - idx` in code points for byte offsets of one text. The text is
/// counted once and each query counts on from the previous offset, so a caller
/// that walks forward through the envelopes of a text pays for it once.
pub struct SuffixChars<'a> {
    text: &'a str,
    total: Option<usize>,
    byte: usize,
    before: usize,
}

impl<'a> SuffixChars<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            total: None,
            byte: 0,
            before: 0,
        }
    }

    /// Code points from byte offset `idx`, a char boundary of the text, to its end.
    pub fn from(&mut self, idx: usize) -> usize {
        let text = self.text;
        let total = *self.total.get_or_insert_with(|| text.chars().count());
        if idx < self.byte {
            self.byte = 0;
            self.before = 0;
        }
        self.before += text.get(self.byte..idx).map_or(0, |s| s.chars().count());
        self.byte = idx;
        total - self.before
    }
}

/// `_json_value_end` on byte offsets.
pub fn json_value_end_bytes(text: &str, start: usize) -> Option<usize> {
    json_value_end_counted(text, start, &mut SuffixChars::new(text))
}

// `_json_value_end` on byte offsets, with the suffix length taken from `chars`.
fn json_value_end_counted(text: &str, start: usize, chars: &mut SuffixChars) -> Option<usize> {
    let idx = skip_ws(text, start);
    if !matches!(text.as_bytes().get(idx), Some(b'{' | b'[')) {
        return None;
    }
    // A code point takes at most four bytes, so past four times the limit the
    // suffix is too long without counting.
    let remaining = text.len() - idx;
    if remaining > MAX_BOUNDARY_SCAN
        && (remaining > 4 * MAX_BOUNDARY_SCAN || chars.from(idx) > MAX_BOUNDARY_SCAN)
    {
        return None;
    }
    raw_decode(text, idx, false).ok().map(|(_, end)| end)
}

/// `_naked_function_end`: end of a wrapper-less call, preferring the depth-0
/// close and falling back to the first loose one.
pub fn naked_function_end(text: &str, start: usize) -> Option<usize> {
    let mut boundary = XmlFunctionBoundary::new(Some(XML_LOOSE_CLOSE_LOOKAHEAD));
    boundary.feed(text, start).or(boundary.loose_end)
}

/// `_wrap_naked_function_calls`: restore missing `<tool_call>` wrappers, or
/// `None` when no call was recovered.
pub fn wrap_naked_function_calls(text: &str) -> Option<String> {
    let re = QWEN_OPEN_RE.as_ref()?;
    let mut parts = String::new();
    let mut pos = 0;
    let mut recovered = false;
    let mut chars = SuffixChars::new(text);
    while pos <= text.len() {
        let Some(m) = re.find_at(text, pos) else {
            break;
        };
        let mut end;
        if m.as_str() == "<tool_call>" {
            let Some((_, span_end)) =
                find_marker_span_end_with(text, m.end(), "</tool_call>", &mut chars)
            else {
                break;
            };
            end = span_end;
            parts.push_str(&text[pos..end]);
        } else {
            let Some(call_end) = naked_function_end(text, m.start() + XML_FUNCTION_OPEN.len())
            else {
                break;
            };
            end = call_end;
            parts.push_str(&text[pos..m.start()]);
            parts.push_str("<tool_call>");
            parts.push_str(&text[m.start()..end]);
            parts.push_str("</tool_call>");
            let after = skip_ws(text, end);
            if text[after..].starts_with("</tool_call>") {
                end = after + "</tool_call>".len();
            }
            recovered = true;
        }
        pos = end;
    }
    if !recovered {
        return None;
    }
    parts.push_str(&text[pos..]);
    Some(parts)
}

/// First offset at or after `idx` that is not ASCII `" \t\r\n"`.
pub fn skip_ws(text: &str, idx: usize) -> usize {
    let b = text.as_bytes();
    let mut i = idx;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// `_xml_function_payload_end`: just past the `</function>` that closes an
/// XML function payload and is followed by `end_marker`.
pub fn xml_function_payload_end(
    text: &str,
    payload_start: usize,
    end_marker: &str,
) -> Option<usize> {
    let idx = skip_ws(text, payload_start);
    if let Some(open) = attr_function_open_at(text, idx) {
        return find_attr_function_span(text, &open).map(|(_, end, _)| end);
    }
    if !text.get(idx..)?.starts_with(XML_FUNCTION_OPEN) {
        return None;
    }
    let mut boundary = XmlFunctionBoundary::new(Some(XML_LOOSE_CLOSE_LOOKAHEAD));
    let mut pos = idx + XML_FUNCTION_OPEN.len();
    while let Some(after) = boundary.feed(text, pos) {
        if text[skip_ws(text, after)..].starts_with(end_marker) {
            return Some(after);
        }
        pos = after;
    }
    None
}

fn find_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(needle).map(|i| from + i)
}

/// `_xml_element_value_end`: end of an XML value, skipping copies of
/// `close_tag` that are followed by neither `next_open` nor the end.
pub fn xml_element_value_end(text: &str, start: usize, close_tag: &str, next_open: &str) -> usize {
    let mut search = start;
    loop {
        let Some(close) = find_from(text, close_tag, search) else {
            return find_from(text, close_tag, start).unwrap_or(text.len());
        };
        let after = skip_ws(text, close + close_tag.len());
        if after >= text.len() || text[after..].starts_with(next_open) {
            return close;
        }
        search = close + close_tag.len();
    }
}

fn is_param_name_char(c: char) -> bool {
    is_word(c) || c == '.' || c == '-'
}

/// Restore `<parameter=name>` for empty parameters that lost their `>`.
pub fn repair_parameter_open_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut search = 0;
    while let Some(open) = find_from(text, XML_PARAMETER_OPEN, search) {
        let name_start = open + XML_PARAMETER_OPEN.len();
        let name_len: usize = text[name_start..]
            .chars()
            .take_while(|&c| is_param_name_char(c))
            .map(char::len_utf8)
            .sum();
        search = name_start;
        if name_len == 0 {
            continue;
        }
        let name_end = name_start + name_len;
        let mut end = name_end;
        if text[end..].starts_with('=') {
            end += 1;
        }
        let rest = text[end..].trim_start_matches(is_space);
        if rest.is_empty()
            || rest.starts_with(XML_PARAMETER_CLOSE)
            || rest.starts_with(XML_FUNCTION_CLOSE)
        {
            out.push_str(&text[last..open]);
            out.push_str(XML_PARAMETER_OPEN);
            out.push_str(&text[name_start..name_end]);
            out.push('>');
            last = end;
        }
        search = end;
    }
    out.push_str(&text[last..]);
    out
}

/// `(key, value)` for each `<parameter=k>v</parameter>` element.
pub fn iter_xml_parameters(params_text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(re) = XML_PARAMETER_OPEN_RE.as_ref() else {
        return out;
    };
    let mut pos = 0;
    while pos <= params_text.len() {
        let Some(caps) = re.captures_at(params_text, pos) else {
            break;
        };
        let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) else {
            break;
        };
        let value_end = xml_element_value_end(
            params_text,
            whole.end(),
            XML_PARAMETER_CLOSE,
            XML_PARAMETER_OPEN,
        );
        out.push((
            name.as_str().to_owned(),
            py_strip(&params_text[whole.end()..value_end]).to_owned(),
        ));
        pos = value_end + XML_PARAMETER_CLOSE.len();
    }
    out
}

/// Match `<param name="k">` or `<parameter name="k">` at `at`: the close tag,
/// the name and the offset just past `>`.
fn attr_param_open(text: &str, at: usize) -> Option<(&'static str, &str, usize)> {
    let rest = &text[at..];
    let (kind_len, close) = if rest.starts_with("<param")
        && rest["<param".len()..].starts_with(is_space)
    {
        ("<param".len(), "</param>")
    } else if rest.starts_with("<parameter") && rest["<parameter".len()..].starts_with(is_space) {
        ("<parameter".len(), "</parameter>")
    } else {
        return None;
    };
    let after_kind = &rest[kind_len..];
    let after_space = after_kind.trim_start_matches(is_space);
    let name_rest = after_space.strip_prefix("name=\"")?;
    let quote = name_rest.find('"')?;
    if quote == 0 {
        return None;
    }
    let name = &name_rest[..quote];
    let tag_rest = name_rest[quote + 1..].trim_start_matches(is_space);
    tag_rest.strip_prefix('>')?;
    let open_end = text.len() - tag_rest.len() + 1;
    Some((close, name, open_end))
}

/// The CDATA alternative of `_ATTR_PARAM_RE`: value and end of the element.
fn attr_param_cdata(text: &str, body: usize, close: &str) -> Option<(String, usize)> {
    let lead = text[body..].trim_start_matches(is_space);
    let content_rest = lead.strip_prefix("<![CDATA[")?;
    let content = text.len() - content_rest.len();
    let mut search = content;
    while let Some(term) = find_from(text, "]]>", search) {
        let after = text[term + 3..].trim_start_matches(is_space);
        if after.starts_with(close) {
            let end = text.len() - after.len() + close.len();
            return Some((text[content..term].to_owned(), end));
        }
        search = term + 1;
    }
    None
}

/// `(key, value)` for each `<param name="k">v</param>` element; a CDATA
/// wrapper is removed and its content kept verbatim.
pub fn iter_attr_xml_parameters(params_text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut search = 0;
    while let Some(at) = find_from(params_text, "<param", search) {
        search = at + 1;
        let Some((close, name, body)) = attr_param_open(params_text, at) else {
            continue;
        };
        if let Some((value, end)) = attr_param_cdata(params_text, body, close) {
            out.push((name.to_owned(), value));
            search = end;
        } else if let Some(close_at) = find_from(params_text, close, body) {
            out.push((
                name.to_owned(),
                py_strip(&params_text[body..close_at]).to_owned(),
            ));
            search = close_at + close.len();
        }
    }
    out
}

/// `_find_attr_function_span`: `(span_start, span_end, payload)` of the
/// element `open` starts, ignoring closes and opens inside CDATA.
pub fn find_attr_function_span(text: &str, open: &AttrOpen) -> Option<(usize, usize, String)> {
    let close = format!("</{}>", open.kind);
    let mut cursor = open.end;
    while cursor < text.len() {
        let cdata_start = find_from(text, "<![CDATA[", cursor);
        let close_tag = find_from(text, &close, cursor)?;
        let mut next_open = attr_element_open_search(text, cursor);
        while let Some(found) = &next_open {
            if found.kind == open.kind {
                break;
            }
            next_open = attr_element_open_search(text, found.end);
        }
        if let Some(found) = &next_open
            && cdata_start.is_none_or(|c| found.start < c)
            && found.start < close_tag
        {
            return None;
        }
        if let Some(cdata) = cdata_start.filter(|&c| c < close_tag) {
            let cdata_end = find_from(text, "]]>", cdata + "<![CDATA[".len())?;
            cursor = cdata_end + "]]>".len();
            continue;
        }
        return Some((
            open.start,
            close_tag + close.len(),
            text[open.end..close_tag].to_owned(),
        ));
    }
    None
}

/// `_find_marker_span_end`: `(payload_end, span_end)` of the close marker
/// that terminates the payload at `payload_start`.
pub fn find_marker_span_end(
    text: &str,
    payload_start: usize,
    end_marker: &str,
) -> Option<(usize, usize)> {
    find_marker_span_end_with(text, payload_start, end_marker, &mut SuffixChars::new(text))
}

/// `find_marker_span_end` for callers that walk forward through the envelopes
/// of `text` with one `chars` counter.
pub fn find_marker_span_end_with(
    text: &str,
    payload_start: usize,
    end_marker: &str,
    chars: &mut SuffixChars,
) -> Option<(usize, usize)> {
    if end_marker == XML_FUNCTION_CLOSE {
        let mut cursor = payload_start;
        while cursor < text.len() {
            let cdata_start = find_from(text, "<![CDATA[", cursor);
            let close_tag = find_from(text, XML_FUNCTION_CLOSE, cursor)?;
            if let Some(cdata) = cdata_start.filter(|&c| c < close_tag) {
                let cdata_end = find_from(text, "]]>", cdata + "<![CDATA[".len())?;
                cursor = cdata_end + "]]>".len();
                continue;
            }
            return Some((close_tag, close_tag + XML_FUNCTION_CLOSE.len()));
        }
        return None;
    }
    let plain = find_from(text, end_marker, payload_start)?;
    let boundary = json_value_end_counted(text, payload_start, chars)
        .or_else(|| xml_function_payload_end(text, payload_start, end_marker));
    if let Some(boundary) = boundary.filter(|&b| b > plain)
        && let Some(later) = find_from(text, end_marker, boundary)
    {
        return Some((later, later + end_marker.len()));
    }
    Some((plain, plain + end_marker.len()))
}

/// `_iter_marker_spans`: `(span_start, span_end, payload)` for each complete
/// marker-delimited call.
pub fn marker_spans(
    text: &str,
    start_marker: &str,
    end_marker: &str,
) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut chars = SuffixChars::new(text);
    while let Some(start) = find_from(text, start_marker, pos) {
        let payload_start = start + start_marker.len();
        let Some((payload_end, span_end)) =
            find_marker_span_end_with(text, payload_start, end_marker, &mut chars)
        else {
            break;
        };
        out.push((start, span_end, text[payload_start..payload_end].to_owned()));
        pos = span_end;
    }
    out
}

/// `_marker_payloads`: the payload of every complete marker-delimited call.
pub fn marker_payloads(text: &str, start_marker: &str, end_marker: &str) -> Vec<String> {
    marker_spans(text, start_marker, end_marker)
        .into_iter()
        .map(|(_, _, payload)| payload)
        .collect()
}

/// `_strip_marker_spans`: remove every complete marker-delimited span.
pub fn strip_marker_spans(text: &str, start_marker: &str, end_marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end, _) in marker_spans(text, start_marker, end_marker) {
        out.push_str(&text[last..start]);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}
