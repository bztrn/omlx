// SPDX-License-Identifier: Apache-2.0
//! Opening-envelope search, partial-marker windows and call evidence.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::{SUPPRESS_PERMANENTLY, ToolCallStreamFilter, find_from, partial_prefix_len};
use crate::py::text::{RE_SPACE, RE_WORD, char_len, is_space, is_word, py_lstrip};
use crate::tools::spans::{XML_FUNCTION_OPEN, attr_element_open_search};

pub(super) const BRACKET_PREFIXES: [&str; 2] = ["[Calling tool:", "[Tool call:"];

static NAMESPACED_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"<([A-Za-z_][{RE_WORD}.\-]*):tool_call>")).ok());
static BRACKET_CALL_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?s)^\[(?:Calling tool|Tool call):{RE_SPACE}*([A-Za-z_][{RE_WORD}.\-]*)(?:\((\{{.*?\}})\))?\]"
    ))
    .ok()
});

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum CacheKey {
    Pair(String),
    Orphan(String),
    Namespaced,
    Bracket,
    SuppressAfter(String),
    AttrFunction,
}

pub(super) type Start = (usize, usize, Option<String>);
pub(super) type StartCache = HashMap<CacheKey, Option<Start>>;

// `re.match(r"^[A-Za-z_][\w.-]*$", s)`; Python `$` also matches before a final newline.
fn is_namespace_name(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| is_word(c) || c == '.' || c == '-')
}

fn could_be_partial_namespaced_open(candidate: &str) -> bool {
    let Some(body) = candidate.strip_prefix('<') else {
        return false;
    };
    if candidate.contains('>') {
        return false;
    }
    if body.is_empty() {
        return true;
    }
    if body.starts_with('/') {
        return false;
    }
    match body.split_once(':') {
        None => is_namespace_name(body),
        Some((ns, suffix)) => is_namespace_name(ns) && "tool_call".starts_with(suffix),
    }
}

// `re.match(rf"\s*[\"']?{re.escape(name)}(?![\w-])", text)`, backtracking over the `\s*` run.
fn name_in_call_position(text: &str, name: &str) -> bool {
    let at = |q: usize| {
        text[q..]
            .strip_prefix(name)
            .is_some_and(|after| !after.chars().next().is_some_and(|c| is_word(c) || c == '-'))
    };
    let run_end = text.len() - py_lstrip(text).len();
    let mut positions: Vec<usize> = text[..run_end].char_indices().map(|(i, _)| i).collect();
    positions.push(run_end);
    positions
        .iter()
        .rev()
        .any(|&p| (text[p..].starts_with(['"', '\'']) && at(p + 1)) || at(p))
}

impl ToolCallStreamFilter {
    pub(super) fn tail_is_payload(&self, tail: &str) -> bool {
        if tail.is_empty() {
            return false;
        }
        if self.opens_payload_at(tail, 0) {
            return true;
        }
        let start = self.opener_at(tail, 0).len();
        if self
            .registered_tool_names
            .iter()
            .any(|name| name_in_call_position(&tail[start..], name))
        {
            return true;
        }
        let mut cursors: BTreeMap<&str, Option<usize>> = self
            .marker_pairs
            .iter()
            .filter(|(m, _)| !m.is_empty())
            .map(|(m, _)| (m.as_str(), find_from(tail, m, start)))
            .collect();
        while let Some((index, marker)) = cursors
            .iter()
            .filter_map(|(&m, &i)| i.map(|i| (i, m)))
            .min()
        {
            if self.opens_payload_at(tail, index) {
                return true;
            }
            cursors.insert(marker, find_from(tail, marker, index + marker.len()));
        }
        false
    }

    /// `_find_start_envelope(text, start)`: (index, consume_len, close marker to wait for); byte offsets.
    pub fn find_start_envelope(
        &self,
        text: &str,
        start: usize,
    ) -> Option<(usize, usize, Option<String>)> {
        self.find_start_envelope_cached(text, start, None)
    }

    pub(super) fn find_start_envelope_cached(
        &self,
        text: &str,
        start: usize,
        mut cache: Option<&mut StartCache>,
    ) -> Option<Start> {
        let mut lookup = |key: CacheKey, compute: &dyn Fn() -> Option<Start>| -> Option<Start> {
            let Some(cache) = cache.as_deref_mut() else {
                return compute();
            };
            match cache.get(&key) {
                Some(hit) if hit.as_ref().is_none_or(|h| h.0 >= start) => hit.clone(),
                _ => {
                    let hit = compute();
                    cache.insert(key, hit.clone());
                    hit
                }
            }
        };

        let mut starts: Vec<Start> = Vec::new();
        for (marker, close) in &self.marker_pairs {
            let compute =
                || find_from(text, marker, start).map(|i| (i, marker.len(), Some(close.clone())));
            starts.extend(lookup(CacheKey::Pair(marker.clone()), &compute));
        }
        for close in &self.orphan_close_markers {
            let compute = || find_from(text, close, start).map(|i| (i, close.len(), None));
            starts.extend(lookup(CacheKey::Orphan(close.clone()), &compute));
        }
        let compute_ns = || {
            let caps = NAMESPACED_OPEN_RE
                .as_ref()?
                .captures_at(text, start.min(text.len()))?;
            let whole = caps.get(0)?;
            let ns = caps.get(1)?.as_str();
            Some((
                whole.start(),
                whole.len(),
                Some(format!("</{ns}:tool_call>")),
            ))
        };
        starts.extend(lookup(CacheKey::Namespaced, &compute_ns));
        let compute_bracket = || {
            let re = BRACKET_CALL_RE.as_ref()?;
            let mut best: Option<Start> = None;
            for bp in BRACKET_PREFIXES {
                let mut found = find_from(text, bp, start);
                while let Some(idx) = found {
                    if best.as_ref().is_some_and(|b| idx >= b.0) {
                        break;
                    }
                    if let Some(m) = re.find(&text[idx..]) {
                        best = Some((idx, m.end(), None));
                        break;
                    }
                    found = find_from(text, bp, idx + 1);
                }
            }
            best
        };
        starts.extend(lookup(CacheKey::Bracket, &compute_bracket));
        for sa_marker in &self.suppress_after_markers {
            let compute = || {
                find_from(text, sa_marker, start)
                    .map(|i| (i, text.len() - i, Some(SUPPRESS_PERMANENTLY.to_string())))
            };
            starts.extend(lookup(CacheKey::SuppressAfter(sa_marker.clone()), &compute));
        }
        let compute_attr = || {
            if self.registered_tool_names.is_empty() {
                return None;
            }
            let mut from = start;
            // An `<invoke ...>` match cannot overlap a `<function ...>` one, so
            // skipping it equals searching the function-only pattern.
            while let Some(open) = attr_element_open_search(text, from) {
                if (self.bare_invoke || open.kind == "function")
                    && self.registered_tool_names.contains(&open.name)
                {
                    return Some((
                        open.start,
                        open.end - open.start,
                        Some(format!("</{}>", open.kind)),
                    ));
                }
                from = open.end;
            }
            None
        };
        starts.extend(lookup(CacheKey::AttrFunction, &compute_attr));

        let mut best: Option<Start> = None;
        for s in starts {
            if best.as_ref().is_none_or(|b| s.0 < b.0) {
                best = Some(s);
            }
        }
        best
    }

    fn could_be_partial_attr_function_open(&self, candidate: &str) -> bool {
        if self.registered_tool_names.is_empty() {
            return false;
        }
        if !candidate.starts_with('<') || candidate.contains('>') {
            return false;
        }
        let tag = if self.bare_invoke && candidate.starts_with("<i") {
            "<invoke"
        } else {
            "<function"
        };
        if tag.starts_with(candidate) {
            return true;
        }
        let Some(rest) = candidate.strip_prefix(tag) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        if !rest.chars().next().is_some_and(is_space) {
            return false;
        }
        let rest = py_lstrip(rest);
        if rest.is_empty() || ["n", "na", "nam", "name", "name="].contains(&rest) {
            return true;
        }
        let Some(after_quote) = rest.strip_prefix("name=\"") else {
            return false;
        };
        match after_quote.split_once('"') {
            None => self
                .registered_tool_names
                .iter()
                .any(|t| t.starts_with(after_quote)),
            Some((tool_name, after_closing_quote)) => {
                self.registered_tool_names.contains(tool_name)
                    && after_closing_quote.chars().all(is_space)
            }
        }
    }

    // Counts chars.
    pub(super) fn partial_suffix_len(&self, text: &str) -> usize {
        let mut keep = 0;
        let mut cap = 128;
        for (marker, _) in &self.marker_pairs {
            keep = keep.max(partial_prefix_len(text, marker));
        }
        if let Some(last_lt) = text.rfind('<') {
            let candidate = &text[last_lt..];
            if could_be_partial_namespaced_open(candidate)
                || self.could_be_partial_attr_function_open(candidate)
            {
                let longest = self
                    .registered_tool_names
                    .iter()
                    .map(|n| char_len(n))
                    .max()
                    .unwrap_or(0);
                cap = cap.max(512).max(longest + 64);
                keep = keep.max(char_len(candidate).min(cap));
            }
        }
        let others = BRACKET_PREFIXES
            .into_iter()
            .chain(self.suppress_after_markers.iter().map(String::as_str))
            .chain(self.orphan_close_markers.iter().map(String::as_str));
        for marker in others {
            keep = keep.max(partial_prefix_len(text, marker));
        }
        if let Some(bracket_idx) = BRACKET_PREFIXES
            .iter()
            .filter_map(|bp| text.rfind(bp))
            .max()
        {
            let candidate = &text[bracket_idx..];
            if !candidate.contains(']') {
                return keep.max(char_len(candidate));
            }
        }
        keep.min(cap)
    }

    pub(super) fn should_drop_tail_at_finish(&self, tail: &str) -> bool {
        if tail.is_empty() {
            return false;
        }
        for (marker, _) in &self.marker_pairs {
            if marker.starts_with(tail) && tail != "]" && !tail.chars().all(|c| c == '\n') {
                return true;
            }
        }
        if self
            .orphan_close_markers
            .iter()
            .any(|c| c.starts_with(tail))
        {
            return true;
        }
        if BRACKET_PREFIXES.iter().any(|bp| tail.starts_with(bp)) {
            return true;
        }
        if self
            .suppress_after_markers
            .iter()
            .any(|sa| sa.starts_with(tail) || tail.starts_with(sa.as_str()))
        {
            return true;
        }
        if self.could_be_partial_attr_function_open(tail) {
            return true;
        }
        let Some(body) = tail.strip_prefix('<') else {
            return false;
        };
        if tail.contains('>') {
            return false;
        }
        if body.is_empty() {
            return true;
        }
        if body.starts_with('/') {
            return false;
        }
        let Some((ns, suffix)) = body.split_once(':') else {
            return false;
        };
        is_namespace_name(ns) && "tool_call".starts_with(suffix)
    }

    pub(super) fn sanitize_prefix_before_suppression(text: &str) -> String {
        if !BRACKET_PREFIXES.iter().any(|bp| text.contains(bp)) {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        while cursor < text.len() {
            let next = BRACKET_PREFIXES
                .iter()
                .filter_map(|bp| find_from(text, bp, cursor).map(|i| (i, *bp)))
                .min_by_key(|&(i, _)| i);
            let Some((bracket_idx, prefix)) = next else {
                out.push_str(&text[cursor..]);
                break;
            };
            out.push_str(&text[cursor..bracket_idx]);
            let after_prefix = bracket_idx + prefix.len();
            match find_from(text, "]", after_prefix) {
                None => cursor = after_prefix,
                Some(close_idx) => {
                    out.push_str(&text[bracket_idx..=close_idx]);
                    cursor = close_idx + 1;
                }
            }
        }
        out
    }

    fn opener_at(&self, text: &str, index: usize) -> &str {
        let rest = text.get(index..).unwrap_or("");
        let mut best = "";
        for (marker, _) in &self.marker_pairs {
            if !marker.is_empty() && rest.starts_with(marker.as_str()) && marker.len() > best.len()
            {
                best = marker;
            }
        }
        best
    }

    fn opens_payload_at(&self, text: &str, index: usize) -> bool {
        let opener = self.opener_at(text, index);
        if opener == XML_FUNCTION_OPEN {
            return true;
        }
        let rest = py_lstrip(text.get(index + opener.len()..).unwrap_or(""));
        rest.is_empty() || rest.starts_with(['<', '{', '[']) || rest.starts_with("call:")
    }
}
