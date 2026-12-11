// SPDX-License-Identifier: Apache-2.0
//! `ToolCallStreamFilter`: hides tool-call markup from streamed content deltas.
//!
//! Positions are byte offsets; every length the Python code takes with `len()`
//! on a `str` (partial-marker windows, caps, the envelope budget) counts chars.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::py::text::{char_len, char_prefix};
use crate::tools::gemma4::parse_k2_tool_calls;
use crate::tools::spans::{
    SuffixChars, XML_FUNCTION_CLOSE, XML_FUNCTION_OPEN, XmlFunctionBoundary,
    find_marker_span_end_with, naked_function_end, skip_ws,
};
use crate::tools::{ExternalParsers, TokenizerProfile, is_mimo_tool_template};

use markers::{BRACKET_PREFIXES, StartCache};

mod markers;
mod scan;

const SUPPRESS_PERMANENTLY: &str = "__suppress_permanently__";
const IFM_CLOSE: &str = "</ifm|tool_calls>";
const TOOL_CALL_CLOSE: &str = "</tool_call>";
const CDATA_OPEN: &str = "<![CDATA[";
const CDATA_CLOSE: &str = "]]>";
const COMPLETED_ENVELOPE_MAX_COUNT: usize = 16;
const COMPLETED_ENVELOPE_MAX_CHARS: usize = 2 * 1024 * 1024;

/// The kind of a [`StreamSegment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentKind {
    Content,
    Envelope,
}

impl SegmentKind {
    /// The Python `kind` string: `"content"` or `"envelope"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            SegmentKind::Content => "content",
            SegmentKind::Envelope => "envelope",
        }
    }
}

/// One visible-content or complete-envelope event, in raw stream order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamSegment {
    pub kind: SegmentKind,
    pub text: String,
}

/// Construction options of [`ToolCallStreamFilter`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterOptions {
    /// Names of the declared tools.
    pub tool_names: BTreeSet<String>,
    /// Treat DeepSeek V4's `"\n\n"` separator as part of the DSML envelope.
    pub consume_dsml_separator: bool,
    /// Keep a FIFO of content and complete-envelope segments.
    pub capture_ordered_segments: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JsonState {
    Undecided,
    ArrayHead,
    Scanning,
    Complete,
    NotJson,
    Xml,
    AttrXml,
}

/// Streaming filter that suppresses tool-call markup from content deltas.
pub struct ToolCallStreamFilter {
    external: Arc<dyn ExternalParsers + Send + Sync>,
    opaque_reasoning: bool,
    marker_pairs: Vec<(String, String)>,
    suppress_after_markers: Vec<String>,
    registered_tool_names: BTreeSet<String>,
    bare_invoke: bool,
    stray_close_markers: Vec<String>,
    orphan_close_markers: Vec<String>,
    marker_trigger_chars: BTreeSet<char>,
    after_naked_function: bool,
    buffer: String,
    suppressing_until: Option<String>,
    suppressing: bool,
    pending_envelope: String,
    pending_start_marker: Option<String>,
    recovery_candidate: String,
    saw_tool_call_envelope: bool,
    completed_envelopes: Vec<String>,
    completed_envelope_chars: usize,
    completed_envelope_overflowed: bool,
    capture_ordered_segments: bool,
    ordered_segments: Vec<StreamSegment>,
    ifm_pending: Option<String>,
    naked_boundary: XmlFunctionBoundary,
    naked_scan_off: usize,
    json_state: JsonState,
    json_depth: i64,
    json_in_string: bool,
    json_escaped: bool,
    json_scan_off: usize,
    json_complete_off: usize,
    attr_func_in_cdata: bool,
    xml_close_off: Option<usize>,
    payload_head: String,
}

fn find_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(needle).map(|i| from + i)
}

// Byte offset where the last `keep` chars of `s` start; `s.len()` for 0.
fn tail_start(s: &str, keep: usize) -> usize {
    if keep == 0 {
        return s.len();
    }
    s.char_indices().rev().nth(keep - 1).map_or(0, |(i, _)| i)
}

// Chars of the longest suffix of `text` that is a proper prefix of `marker`.
fn partial_prefix_len(text: &str, marker: &str) -> usize {
    let max_len = char_len(marker).saturating_sub(1);
    (1..=max_len)
        .rev()
        .find(|&n| text.ends_with(char_prefix(marker, n)))
        .unwrap_or(0)
}

impl ToolCallStreamFilter {
    /// `ToolCallStreamFilter(tokenizer, tools=..., ...)` with the registered names already derived.
    pub fn new(
        tokenizer: Option<&TokenizerProfile>,
        options: FilterOptions,
        external: Arc<dyn ExternalParsers + Send + Sync>,
    ) -> Self {
        let start = tokenizer.and_then(|t| t.tool_call_start.as_deref());
        let marker_end = tokenizer
            .and_then(|t| t.tool_call_end.as_deref())
            .unwrap_or("");
        let opaque_reasoning =
            !options.consume_dsml_separator && start == Some("<\u{ff5c}DSML\u{ff5c} calls>");
        let marker = start.unwrap_or("");
        let mut marker_pairs: Vec<(String, String)> = [
            ("]<]minimax[>[<tool_call>", "]<]minimax[>[</tool_call>"),
            ("<|tool_call_start|>", "<|tool_call_end|>"),
            ("<tool_call>", TOOL_CALL_CLOSE),
            (XML_FUNCTION_OPEN, XML_FUNCTION_CLOSE),
        ]
        .iter()
        .map(|&(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let mut suppress_after_markers = Vec::new();
        if !marker.is_empty() {
            if marker_end.is_empty() {
                suppress_after_markers.push(marker.to_string());
            } else {
                marker_pairs.insert(0, (marker.to_string(), marker_end.to_string()));
            }
        }
        let is_dsml_tool_marker = marker == "<\u{ff5c}DSML\u{ff5c}tool_calls>"
            && marker_end == "</\u{ff5c}DSML\u{ff5c}tool_calls>";
        if is_dsml_tool_marker && options.consume_dsml_separator {
            marker_pairs.insert(0, (format!("\n\n{marker}"), marker_end.to_string()));
        }
        let stray_close_markers = if marker == "<|tool_call>" && marker_end == "<tool_call|>" {
            vec![marker_end.to_string()]
        } else {
            Vec::new()
        };
        let mut orphan_close_markers = vec!["<|tool_call_end|>".to_string()];
        let is_xml_close = marker_end.starts_with("</") && marker_end.ends_with('>');
        if !marker_end.is_empty() && !is_xml_close && marker_end != "<|tool_call_end|>" {
            orphan_close_markers.push(marker_end.to_string());
        }
        let marker_trigger_chars = std::iter::once("<")
            .chain(suppress_after_markers.iter().map(String::as_str))
            .chain(orphan_close_markers.iter().map(String::as_str))
            .chain(stray_close_markers.iter().map(String::as_str))
            .chain(BRACKET_PREFIXES)
            .chain(marker_pairs.iter().map(|(m, _)| m.as_str()))
            .filter_map(|m| m.chars().next())
            .collect();
        Self {
            external,
            opaque_reasoning,
            marker_pairs,
            suppress_after_markers,
            registered_tool_names: options.tool_names,
            bare_invoke: is_mimo_tool_template(tokenizer.and_then(|t| t.chat_template.as_deref())),
            stray_close_markers,
            orphan_close_markers,
            marker_trigger_chars,
            after_naked_function: false,
            buffer: String::new(),
            suppressing_until: None,
            suppressing: false,
            pending_envelope: String::new(),
            pending_start_marker: None,
            recovery_candidate: String::new(),
            saw_tool_call_envelope: false,
            completed_envelopes: Vec::new(),
            completed_envelope_chars: 0,
            completed_envelope_overflowed: false,
            capture_ordered_segments: options.capture_ordered_segments,
            ordered_segments: Vec::new(),
            ifm_pending: None,
            naked_boundary: XmlFunctionBoundary::new(None),
            naked_scan_off: 0,
            json_state: JsonState::Undecided,
            json_depth: 0,
            json_in_string: false,
            json_escaped: false,
            json_scan_off: 0,
            json_complete_off: 0,
            attr_func_in_cdata: false,
            xml_close_off: None,
            payload_head: String::new(),
        }
    }

    /// Whether this filter should run for tool-enabled streams.
    pub fn active(&self) -> bool {
        true
    }

    /// Return and clear an unterminated paired envelope captured at EOF.
    pub fn take_recovery_candidate(&mut self) -> String {
        std::mem::take(&mut self.recovery_candidate)
    }

    /// Whether the withheld tail holds a truncated call, not quoted prose.
    pub fn recovery_candidate_is_payload(&self) -> bool {
        self.tail_is_payload(&self.recovery_candidate)
    }

    /// Return complete suppressed envelopes ready for exact parsing.
    pub fn take_completed_envelopes(&mut self) -> Vec<String> {
        self.completed_envelope_chars = 0;
        std::mem::take(&mut self.completed_envelopes)
    }

    /// Return content and envelope events in their exact raw stream order.
    pub fn take_ordered_segments(&mut self) -> Vec<StreamSegment> {
        std::mem::take(&mut self.ordered_segments)
    }

    /// Whether an envelope exceeded the bounded early-stream queue.
    pub fn completed_envelope_overflowed(&self) -> bool {
        self.completed_envelope_overflowed
    }

    /// Whether model output is currently buffered inside a tool envelope.
    pub fn envelope_open(&self) -> bool {
        self.suppressing || self.suppressing_until.is_some() || self.ifm_pending.is_some()
    }

    /// Whether withheld markup is a tool call, not a marker quoted in prose.
    pub fn call_markup_seen(&self) -> bool {
        if self.saw_tool_call_envelope || self.suppressing || self.ifm_pending.is_some() {
            return true;
        }
        if self.suppressing_until.is_none() {
            return false;
        }
        self.tail_is_payload(&format!("{}{}", self.pending_envelope, self.buffer))
    }

    fn record_content(&mut self, out: &mut String, text: &str) {
        if text.is_empty() {
            return;
        }
        out.push_str(text);
        if self.capture_ordered_segments {
            self.ordered_segments.push(StreamSegment {
                kind: SegmentKind::Content,
                text: text.to_string(),
            });
        }
    }

    fn record_completed_envelope(&mut self, completed: &str) {
        if self.tail_is_payload(completed) {
            self.saw_tool_call_envelope = true;
        }
        if !self.capture_ordered_segments || self.completed_envelope_overflowed {
            return;
        }
        let chars = char_len(completed);
        if self.completed_envelopes.len() >= COMPLETED_ENVELOPE_MAX_COUNT
            || self.completed_envelope_chars + chars > COMPLETED_ENVELOPE_MAX_CHARS
        {
            self.completed_envelope_overflowed = true;
            self.completed_envelopes.clear();
            self.completed_envelope_chars = 0;
            self.ordered_segments
                .retain(|s| s.kind != SegmentKind::Envelope);
            return;
        }
        self.completed_envelopes.push(completed.to_string());
        self.completed_envelope_chars += chars;
        self.ordered_segments.push(StreamSegment {
            kind: SegmentKind::Envelope,
            text: completed.to_string(),
        });
    }

    fn clear_pending_envelope(&mut self) {
        self.pending_envelope.clear();
        self.pending_start_marker = None;
        self.reset_json_scan();
    }

    fn strip_stray_closes(&self, mut text: String) -> String {
        for close in &self.stray_close_markers {
            if text.contains(close.as_str()) {
                text = text.replace(close.as_str(), "");
            }
        }
        text
    }

    fn unwind_withheld_at_eof(
        &mut self,
        candidate: &str,
        marker: String,
        start_marker: &str,
    ) -> String {
        let mut out = String::new();
        let mut cache = StartCache::new();
        let mut marker = marker;
        let mut pos = start_marker.len().min(candidate.len());
        let mut env_start = 0;
        let mut chars = SuffixChars::new(candidate);
        loop {
            if marker == SUPPRESS_PERMANENTLY {
                self.suppressing = true;
                break;
            }
            let found = if marker == XML_FUNCTION_CLOSE {
                naked_function_end(candidate, pos).map(|end| (end - marker.len(), end))
            } else {
                find_marker_span_end_with(candidate, pos, &marker, &mut chars)
            };
            let Some((_, span_end)) = found else {
                if env_start < candidate.len() {
                    self.recovery_candidate = candidate[env_start..].to_string();
                }
                break;
            };
            pos = span_end;
            if marker == XML_FUNCTION_CLOSE {
                self.record_completed_envelope(&candidate[env_start..pos]);
                let after = skip_ws(candidate, pos);
                if candidate[after..].starts_with(TOOL_CALL_CLOSE) {
                    pos = after + TOOL_CALL_CLOSE.len();
                }
            }
            let mut entered_envelope = false;
            while let Some((idx, consume_len, close)) =
                self.find_start_envelope_cached(candidate, pos, Some(&mut cache))
            {
                if idx > pos {
                    out.push_str(&Self::sanitize_prefix_before_suppression(
                        &candidate[pos..idx],
                    ));
                }
                env_start = idx;
                pos = idx + consume_len;
                if let Some(close) = close {
                    marker = close;
                    entered_envelope = true;
                    break;
                }
            }
            if !entered_envelope {
                self.buffer = candidate[pos..].to_string();
                break;
            }
        }
        self.strip_stray_closes(out)
    }

    /// Feed a content delta, return the portion safe to emit.
    pub fn feed(&mut self, text: &str) -> String {
        if self.opaque_reasoning {
            return text.to_string();
        }
        if self.suppressing || text.is_empty() {
            return String::new();
        }
        if let Some(parts) = self.ifm_pending.as_mut() {
            parts.push_str(text);
            return String::new();
        }

        let mut out = String::new();
        if self.buffer.is_empty()
            && !self.after_naked_function
            && self.suppressing_until.is_none()
            && !text.chars().any(|c| self.marker_trigger_chars.contains(&c))
        {
            self.record_content(&mut out, text);
            return out;
        }

        self.buffer.push_str(text);
        while !self.buffer.is_empty() {
            if self.after_naked_function {
                let stripped = self.buffer.trim_start_matches([' ', '\t', '\r', '\n']);
                if stripped.is_empty() || TOOL_CALL_CLOSE.starts_with(stripped) {
                    break;
                }
                if let Some(rest) = stripped.strip_prefix(TOOL_CALL_CLOSE) {
                    self.buffer = rest.to_string();
                }
                self.after_naked_function = false;
                if self.buffer.is_empty() {
                    break;
                }
            }
            if self.suppressing_until.as_deref() == Some(SUPPRESS_PERMANENTLY) {
                self.suppressing = true;
                self.suppressing_until = None;
                self.buffer.clear();
                break;
            }

            if let Some(until) = self.suppressing_until.clone() {
                let buffer = std::mem::take(&mut self.buffer);
                let end_idx = self.find_suppression_end(&buffer);
                self.buffer = buffer;
                let Some(end_idx) = end_idx else {
                    let keep = if until == "</function>"
                        || until == "</invoke>"
                        || self.json_state == JsonState::AttrXml
                    {
                        if self.attr_func_in_cdata {
                            partial_prefix_len(&self.buffer, CDATA_CLOSE)
                        } else {
                            partial_prefix_len(&self.buffer, &until)
                                .max(partial_prefix_len(&self.buffer, CDATA_OPEN))
                        }
                    } else {
                        partial_prefix_len(&self.buffer, &until)
                    };
                    let split = tail_start(&self.buffer, keep);
                    self.pending_envelope.push_str(&self.buffer[..split]);
                    self.shift_json_scan(split);
                    self.buffer.drain(..split);
                    break;
                };
                let span_end = end_idx + until.len();
                let completed = format!("{}{}", self.pending_envelope, &self.buffer[..span_end]);
                if self.pending_start_marker.as_deref() == Some(XML_FUNCTION_OPEN) {
                    self.after_naked_function = true;
                }
                self.record_completed_envelope(&completed);
                self.buffer.drain(..span_end);
                self.suppressing_until = None;
                self.clear_pending_envelope();
                continue;
            }

            if let Some((idx, consume_len, close_marker)) =
                self.find_start_envelope(&self.buffer, 0)
            {
                let opening_marker = self.buffer[idx..idx + consume_len].to_string();
                if idx > 0 {
                    let prefix = Self::sanitize_prefix_before_suppression(&self.buffer[..idx]);
                    self.record_content(&mut out, &prefix);
                }
                self.buffer.drain(..idx + consume_len);
                if close_marker.as_deref() == Some(IFM_CLOSE) {
                    self.ifm_pending = Some(opening_marker + &std::mem::take(&mut self.buffer));
                    break;
                }
                if let Some(close) = close_marker {
                    let permanent = close == SUPPRESS_PERMANENTLY;
                    self.suppressing_until = Some(close);
                    if !permanent {
                        self.pending_envelope = opening_marker.clone();
                        self.pending_start_marker = Some(opening_marker);
                        self.reset_json_scan();
                    }
                }
                continue;
            }

            let keep = self.partial_suffix_len(&self.buffer);
            let split = tail_start(&self.buffer, keep);
            let emitted: String = self.buffer.drain(..split).collect();
            self.record_content(&mut out, &emitted);
            break;
        }
        self.strip_stray_closes(out)
    }

    /// Flush remaining safe buffer content at end of stream.
    pub fn finish(&mut self) -> String {
        if self.opaque_reasoning {
            return String::new();
        }
        if self.after_naked_function {
            if self.buffer.trim_start_matches([' ', '\t', '\r', '\n']) == TOOL_CALL_CLOSE {
                self.buffer.clear();
            }
            self.after_naked_function = false;
        }
        if let Some(raw) = self.ifm_pending.take() {
            return parse_k2_tool_calls(&raw, None, &*self.external).0;
        }
        if self.suppressing {
            self.buffer.clear();
            self.suppressing_until = None;
            self.clear_pending_envelope();
            return String::new();
        }

        let mut recovered = String::new();
        if let Some(marker) = self.suppressing_until.take() {
            let mut candidate = std::mem::take(&mut self.pending_envelope);
            candidate.push_str(&std::mem::take(&mut self.buffer));
            let start_marker = self.pending_start_marker.take().unwrap_or_default();
            self.clear_pending_envelope();
            recovered = self.unwind_withheld_at_eof(&candidate, marker, &start_marker);
            if self.suppressing {
                return recovered;
            }
        }

        let buffer = std::mem::take(&mut self.buffer);
        let keep = self.partial_suffix_len(&buffer);
        let split = tail_start(&buffer, keep);
        if split == 0 {
            if self.should_drop_tail_at_finish(&buffer) {
                return recovered;
            }
            return recovered + &buffer;
        }
        let (head, tail) = buffer.split_at(split);
        let mut buf = head.to_string();
        if !self.should_drop_tail_at_finish(tail) {
            buf.push_str(tail);
        }
        recovered + &self.strip_stray_closes(buf)
    }
}
