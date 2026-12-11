// SPDX-License-Identifier: Apache-2.0
//! Python `str` character classes and code-point indexing.

/// Python `re` `\w` spelled for the Rust `regex` crate.
pub const RE_WORD: &str = r"[\p{L}\p{N}_]";
/// Python `re` `\s` spelled for the Rust `regex` crate.
pub const RE_SPACE: &str = r"[\s\x1c-\x1f]";

/// `str.isspace()` for one character; also Python `re` `\s`.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python `re` `\w` for one character.
pub fn is_word(c: char) -> bool {
    c == '_' || is_letter_or_number(c)
}

fn is_letter_or_number(c: char) -> bool {
    use std::sync::OnceLock;
    static RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^[\p{L}\p{N}]$").ok())
        .as_ref()
        .is_some_and(|re| {
            let mut buf = [0u8; 4];
            re.is_match(c.encode_utf8(&mut buf))
        })
}

/// `str.strip()`.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `str.lstrip()`.
pub fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `str.rstrip()`.
pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `len(s)`: the number of code points.
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Byte offset of code point index `chars`, or `s.len()` past the end.
pub fn char_to_byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// `s[:chars]`.
pub fn char_prefix(s: &str, chars: usize) -> &str {
    &s[..char_to_byte(s, chars)]
}
