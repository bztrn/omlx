// SPDX-License-Identifier: Apache-2.0
//! Separation of `<think>...</think>` reasoning from content (`omlx/api/thinking.py`).

use std::collections::HashMap;

use crate::py::text::{is_space, py_lstrip, py_rstrip, py_strip};

const OPEN_TAG: &str = "<think>";
const CLOSE_TAG: &str = "</think>";
const MINIMAX_OPEN_TAG: &str = "<mm:think>";
const MINIMAX_CLOSE_TAG: &str = "</mm:think>";
const HY3_OPEN_TAG: &str = "<think:opensource>";
const HY3_CLOSE_TAG: &str = "</think:opensource>";
const TURN_START_TAGS: [&str; 4] = [
    "<|im_start|>",
    "<|start_header_id|>",
    "<start_of_turn>",
    "<\u{ff5c}Assistant\u{ff5c}>",
];

/// What the thinking helpers ask a tokenizer.
pub trait ThinkingTokenizer {
    /// A string attribute (`think_start`, `think_end`, `name_or_path`), `None` when absent.
    fn attr(&self, name: &str) -> Option<&str>;
    /// An integer attribute (`think_start_id`, `think_end_id`) as `int()` reads it.
    fn id_attr(&self, name: &str) -> Option<i64>;
    /// `convert_tokens_to_ids(token)`, `None` for an unknown token or an error.
    fn token_id(&self, token: &str) -> Option<i64>;
    /// `encode(text, add_special_tokens=False)`, `None` when encoding fails.
    fn encode(&self, text: &str) -> Option<Vec<i64>>;
}

/// A tokenizer recorded as data: the answers it gives for each string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenizerFacts {
    pub think_start: Option<String>,
    pub think_end: Option<String>,
    pub name_or_path: Option<String>,
    pub think_start_id: Option<i64>,
    pub think_end_id: Option<i64>,
    pub token_ids: HashMap<String, Option<i64>>,
    pub encodings: HashMap<String, Option<Vec<i64>>>,
}

impl ThinkingTokenizer for TokenizerFacts {
    fn attr(&self, name: &str) -> Option<&str> {
        match name {
            "think_start" => self.think_start.as_deref(),
            "think_end" => self.think_end.as_deref(),
            "name_or_path" => self.name_or_path.as_deref(),
            _ => None,
        }
    }

    fn id_attr(&self, name: &str) -> Option<i64> {
        match name {
            "think_start_id" => self.think_start_id,
            "think_end_id" => self.think_end_id,
            _ => None,
        }
    }

    fn token_id(&self, token: &str) -> Option<i64> {
        self.token_ids.get(token).copied().flatten()
    }

    fn encode(&self, text: &str) -> Option<Vec<i64>> {
        self.encodings.get(text).cloned().flatten()
    }
}

/// Rewrites MiniMax and HY3 think tags to `<think>` / `</think>`.
pub fn normalize_think_tags(text: &str) -> String {
    text.replace(MINIMAX_OPEN_TAG, OPEN_TAG)
        .replace(MINIMAX_CLOSE_TAG, CLOSE_TAG)
        .replace(HY3_OPEN_TAG, OPEN_TAG)
        .replace(HY3_CLOSE_TAG, CLOSE_TAG)
}

fn think_end_token_ids(tok: &dyn ThinkingTokenizer) -> Option<Vec<i64>> {
    if let Some(id) = tok.id_attr("think_end_id") {
        return Some(vec![id]);
    }
    let tag = match tok.attr("think_end") {
        Some(t) if !t.is_empty() => t,
        _ => CLOSE_TAG,
    };
    if let Some(ids) = tok.encode(tag).filter(|ids| !ids.is_empty()) {
        return Some(ids);
    }
    tok.token_id(CLOSE_TAG).map(|id| vec![id])
}

/// Index of the last chat turn marker in `prompt_token_ids`.
pub fn final_turn_start(tok: &dyn ThinkingTokenizer, prompt_token_ids: &[i64]) -> Option<usize> {
    let markers: Vec<i64> = TURN_START_TAGS
        .iter()
        .filter_map(|tag| tok.token_id(tag))
        .collect();
    if markers.is_empty() {
        return None;
    }
    prompt_token_ids.iter().rposition(|id| markers.contains(id))
}

/// Whether the model thinks only in one block at the start of its output.
pub fn leading_thinking_only(tok: Option<&dyn ThinkingTokenizer>) -> bool {
    let Some(tok) = tok else {
        return false;
    };
    if tok.attr("think_start") == Some(MINIMAX_OPEN_TAG) {
        return true;
    }
    tok.attr("name_or_path").is_some_and(|name| {
        let lower = name.to_lowercase();
        lower.contains("qwen3") || name.contains("Qwen3") || lower.contains("qwen4")
    })
}

/// Whether the engine would prepend the think tag for this prompt, and the tag.
pub fn prompt_opens_thinking(
    tok: Option<&dyn ThinkingTokenizer>,
    prompt: &str,
    prompt_token_ids: Option<&[i64]>,
) -> (bool, String) {
    let think_tag = tok
        .and_then(|t| t.attr("think_start"))
        .filter(|t| !t.is_empty())
        .unwrap_or(OPEN_TAG)
        .to_string();
    let Some(tok) = tok else {
        return (py_rstrip(prompt).ends_with(&think_tag), think_tag);
    };
    let Some(start_id) = tok
        .id_attr("think_start_id")
        .or_else(|| tok.token_id(&think_tag))
    else {
        return (false, think_tag);
    };
    let prompt_ids = match prompt_token_ids {
        Some(ids) => ids.to_vec(),
        None => tok.encode(prompt).unwrap_or_default(),
    };
    if prompt_ids.is_empty() || start_id == 0 {
        return (false, think_tag);
    }
    let tail_from = match final_turn_start(tok, &prompt_ids) {
        Some(i) => i,
        None => prompt_ids.len().saturating_sub(3),
    };
    let last_tokens = &prompt_ids[tail_from..];
    let Some(last_idx) = last_tokens.iter().rposition(|&id| id == start_id) else {
        return (false, think_tag);
    };
    let after_start = &last_tokens[last_idx + 1..];
    if !after_start.is_empty()
        && let Some(end_ids) = think_end_token_ids(tok)
        && after_start.contains(&end_ids[0])
    {
        return (false, think_tag);
    }
    (true, think_tag)
}

/// Options of `extract_thinking`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtractOptions {
    pub truncated: bool,
    pub start_in_thinking: bool,
    pub leading_only: bool,
}

/// Splits complete output into `(thinking, content)`.
pub fn extract_thinking(text: &str, opts: ExtractOptions) -> (String, String) {
    if text.is_empty() {
        return (String::new(), String::new());
    }
    let mut text = normalize_think_tags(text);
    if opts.start_in_thinking && !py_lstrip(&text).starts_with(OPEN_TAG) {
        text = format!("{OPEN_TAG}{text}");
    }
    if opts.leading_only {
        return extract_leading_thinking(&text, opts.truncated, opts.start_in_thinking);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut remaining = text.clone();
    while let Some(open) = remaining.find(OPEN_TAG) {
        let body_start = open + OPEN_TAG.len();
        let Some(rel) = remaining[body_start..].find(CLOSE_TAG) else {
            break;
        };
        let close = body_start + rel;
        parts.push(remaining[body_start..close].to_string());
        remaining = format!(
            "{}{}",
            &remaining[..open],
            &remaining[close + CLOSE_TAG.len()..]
        );
    }
    if opts.truncated
        && let Some((before, after)) = remaining.split_once(OPEN_TAG)
    {
        parts.push(after.to_string());
        remaining = before.to_string();
    }
    if !parts.is_empty() {
        return (
            py_strip(&parts.join("\n")).to_string(),
            py_strip(&remaining).to_string(),
        );
    }
    let has_open = text.contains(OPEN_TAG);
    let has_close = text.contains(CLOSE_TAG);
    if has_close
        && !has_open
        && let Some(close) = text.find(CLOSE_TAG)
    {
        return (
            py_strip(&text[..close]).to_string(),
            py_strip(&text[close + CLOSE_TAG.len()..]).to_string(),
        );
    }
    if has_open
        && !has_close
        && let Some(open) = text.find(OPEN_TAG)
    {
        let joined = format!("{}{}", &text[..open], &text[open + OPEN_TAG.len()..]);
        return (String::new(), py_strip(&joined).to_string());
    }
    (String::new(), text)
}

fn extract_leading_thinking(
    text: &str,
    truncated: bool,
    start_in_thinking: bool,
) -> (String, String) {
    let mut body = py_lstrip(text);
    if let Some(rest) = body.strip_prefix(OPEN_TAG) {
        body = rest;
    } else if let Some(rest) = body.strip_prefix(CLOSE_TAG) {
        return (String::new(), py_strip(rest).to_string());
    } else if !start_in_thinking {
        return (String::new(), text.to_string());
    }
    match body.find(CLOSE_TAG) {
        None if truncated => (py_strip(body).to_string(), String::new()),
        None => (String::new(), py_strip(body).to_string()),
        Some(end) => (
            py_strip(&body[..end]).to_string(),
            py_strip(&body[end + CLOSE_TAG.len()..]).to_string(),
        ),
    }
}

/// Streaming separator of thinking and content.
#[derive(Clone, Debug, Default)]
pub struct ThinkingParser {
    in_thinking: bool,
    buffer: String,
    leading_only: bool,
    tags_done: bool,
    text_seen: bool,
    close_seen: bool,
    thinking_accumulated: String,
    content_emitted: bool,
}

impl ThinkingParser {
    /// `ThinkingParser(start_in_thinking=..., leading_only=...)`.
    pub fn new(start_in_thinking: bool, leading_only: bool) -> Self {
        Self {
            in_thinking: start_in_thinking,
            leading_only,
            ..Self::default()
        }
    }

    /// Feeds a chunk and returns `(thinking_delta, content_delta)`.
    pub fn feed(&mut self, chunk: &str) -> (String, String) {
        if chunk.is_empty() {
            return (String::new(), String::new());
        }
        let text = std::mem::take(&mut self.buffer) + chunk;
        let mut thinking = String::new();
        let mut content = String::new();
        let mut i = 0;
        while i < text.len() {
            if self.tags_done {
                content.push_str(&text[i..]);
                break;
            }
            let rest = &text[i..];
            if rest.starts_with('<') {
                let can_open = !self.leading_only || !self.text_seen;
                if can_open && rest.starts_with(OPEN_TAG) {
                    self.in_thinking = true;
                    i += OPEN_TAG.len();
                    continue;
                }
                if can_open && rest.starts_with(HY3_OPEN_TAG) {
                    self.in_thinking = true;
                    i += HY3_OPEN_TAG.len();
                    continue;
                }
                if rest.starts_with(CLOSE_TAG) {
                    self.close_thinking();
                    i += CLOSE_TAG.len();
                    continue;
                }
                if rest.starts_with(HY3_CLOSE_TAG) {
                    self.close_thinking();
                    i += HY3_CLOSE_TAG.len();
                    continue;
                }
                if could_be_tag(rest) {
                    self.buffer = rest.to_string();
                    break;
                }
                self.text_seen = true;
                if self.in_thinking {
                    thinking.push('<');
                } else {
                    content.push('<');
                    if self.leading_only {
                        self.tags_done = true;
                    }
                }
                i += 1;
            } else {
                let Some(c) = rest.chars().next() else {
                    break;
                };
                if !is_space(c) {
                    self.text_seen = true;
                }
                if self.in_thinking {
                    thinking.push(c);
                } else {
                    content.push(c);
                    if self.leading_only && self.text_seen {
                        self.tags_done = true;
                    }
                }
                i += c.len_utf8();
            }
        }
        self.thinking_accumulated.push_str(&thinking);
        if !content.is_empty() {
            self.content_emitted = true;
        }
        (thinking, content)
    }

    fn close_thinking(&mut self) {
        self.in_thinking = false;
        self.close_seen = true;
        if self.leading_only {
            self.tags_done = true;
        }
    }

    /// Flushes the withheld partial tag and recovers an unclosed block as content.
    pub fn finish(&mut self, truncated: bool, has_tool_calls: bool) -> (String, String) {
        let partial = std::mem::take(&mut self.buffer);
        if !truncated
            && !has_tool_calls
            && self.in_thinking
            && !self.close_seen
            && !self.content_emitted
            && !self.thinking_accumulated.is_empty()
        {
            self.content_emitted = true;
            return (
                String::new(),
                format!("{}{partial}", self.thinking_accumulated),
            );
        }
        if partial.is_empty() {
            return (String::new(), String::new());
        }
        if self.in_thinking {
            self.thinking_accumulated.push_str(&partial);
            (partial, String::new())
        } else {
            self.content_emitted = true;
            (String::new(), partial)
        }
    }
}

// A proper prefix of one of the four tags; the tags are ASCII, so byte length is char length.
fn could_be_tag(text: &str) -> bool {
    text.len() < HY3_CLOSE_TAG.len()
        && [OPEN_TAG, CLOSE_TAG, HY3_OPEN_TAG, HY3_CLOSE_TAG]
            .iter()
            .any(|tag| text.len() < tag.len() && tag.starts_with(text))
}
