// SPDX-License-Identifier: Apache-2.0
//! Declared volatile fields: what the comparators ignore, mask or concatenate.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// The value a masked field is replaced with on both sides.
pub const MASKED: &str = "<masked>";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Any,
    Key(String),
}

/// A JSON Pointer in which a `*` segment matches every member or item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern(Vec<Segment>);

impl Pattern {
    /// Parse `/a/*/b`; the empty string addresses the whole document.
    pub fn parse(text: &str) -> Result<Self> {
        if text.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let Some(rest) = text.strip_prefix('/') else {
            bail!("pointer pattern '{text}' must start with '/'");
        };
        Ok(Self(
            rest.split('/')
                .map(|segment| match segment {
                    "*" => Segment::Any,
                    key => Segment::Key(key.replace("~1", "/").replace("~0", "~")),
                })
                .collect(),
        ))
    }

    /// Call `visit` with the concrete pointer and the value of every match.
    pub fn visit(&self, value: &mut Value, visit: &mut dyn FnMut(&str, &mut Value)) {
        walk(&self.0, value, &mut String::new(), visit);
    }
}

fn walk(
    segments: &[Segment],
    value: &mut Value,
    pointer: &mut String,
    visit: &mut dyn FnMut(&str, &mut Value),
) {
    let Some((segment, rest)) = segments.split_first() else {
        visit(pointer, value);
        return;
    };
    let length = pointer.len();
    let mut descend = |key: &str, child: &mut Value, pointer: &mut String| {
        pointer.push('/');
        pointer.push_str(key);
        walk(rest, child, pointer, visit);
        pointer.truncate(length);
    };
    match (segment, value) {
        (Segment::Any, Value::Object(map)) => {
            for (key, child) in map.iter_mut() {
                descend(key, child, pointer);
            }
        }
        (Segment::Any, Value::Array(items)) => {
            for (index, child) in items.iter_mut().enumerate() {
                descend(&index.to_string(), child, pointer);
            }
        }
        (Segment::Key(key), Value::Object(map)) => {
            if let Some(child) = map.get_mut(key) {
                descend(key, child, pointer);
            }
        }
        (Segment::Key(key), Value::Array(items)) => {
            if let Some(child) = key.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
                descend(key, child, pointer);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    path: String,
    #[serde(default)]
    json: Vec<String>,
    #[serde(default)]
    delta: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMasks {
    version: u32,
    ignore_response_headers: Vec<String>,
    mask_response_headers: Vec<String>,
    rules: Vec<RawRule>,
}

#[derive(Debug)]
struct Rule {
    path: Regex,
    json: Vec<Pattern>,
    delta: Vec<Pattern>,
}

/// How a response header takes part in a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderRule {
    /// Values must be equal.
    Compare,
    /// Only presence must be equal.
    Mask,
    /// The header is not compared.
    Ignore,
}

/// The patterns that apply to one request path.
#[derive(Debug, Default)]
pub struct Selection<'a> {
    json: Vec<&'a Pattern>,
    delta: Vec<&'a Pattern>,
}

impl Selection<'_> {
    /// Replace every masked field that is present with [`MASKED`].
    pub fn mask(&self, value: &mut Value) {
        for pattern in &self.json {
            pattern.visit(value, &mut |_, field| {
                *field = Value::String(MASKED.to_owned());
            });
        }
    }

    /// Empty every delta string and return them as (pointer, text) in pointer order.
    pub fn take_deltas(&self, value: &mut Value) -> Vec<(String, String)> {
        let mut taken = BTreeSet::new();
        for pattern in &self.delta {
            pattern.visit(value, &mut |pointer, field| {
                if let Value::String(text) = field {
                    taken.insert((pointer.to_owned(), std::mem::take(text)));
                }
            });
        }
        taken.into_iter().collect()
    }
}

/// A parsed masks file.
#[derive(Debug)]
pub struct Masks {
    ignore_headers: BTreeSet<String>,
    mask_headers: BTreeSet<String>,
    rules: Vec<Rule>,
}

impl Masks {
    /// Parse the text of a masks file (version 1).
    pub fn parse(text: &str) -> Result<Self> {
        let raw: RawMasks = serde_json::from_str(text).context("masks file")?;
        if raw.version != 1 {
            bail!("unsupported masks version {}", raw.version);
        }
        let patterns = |texts: &[String]| -> Result<Vec<Pattern>> {
            texts.iter().map(|text| Pattern::parse(text)).collect()
        };
        let rules = raw
            .rules
            .iter()
            .map(|rule| {
                Ok(Rule {
                    path: Regex::new(&format!("^(?:{})$", rule.path))
                        .with_context(|| format!("rule path '{}'", rule.path))?,
                    json: patterns(&rule.json)?,
                    delta: patterns(&rule.delta)?,
                })
            })
            .collect::<Result<Vec<Rule>>>()?;
        let lower = |names: Vec<String>| -> BTreeSet<String> {
            names.iter().map(|name| name.to_lowercase()).collect()
        };
        Ok(Self {
            ignore_headers: lower(raw.ignore_response_headers),
            mask_headers: lower(raw.mask_response_headers),
            rules,
        })
    }

    /// The union of the rules whose `path` matches the whole request path.
    pub fn select(&self, path: &str) -> Selection<'_> {
        let mut selection = Selection::default();
        for rule in self.rules.iter().filter(|rule| rule.path.is_match(path)) {
            selection.json.extend(&rule.json);
            selection.delta.extend(&rule.delta);
        }
        selection
    }

    /// How the response header `name` (lower case) is compared.
    pub fn header_rule(&self, name: &str) -> HeaderRule {
        if self.ignore_headers.contains(name) {
            HeaderRule::Ignore
        } else if self.mask_headers.contains(name) {
            HeaderRule::Mask
        } else {
            HeaderRule::Compare
        }
    }
}
