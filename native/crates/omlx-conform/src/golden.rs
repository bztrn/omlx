// SPDX-License-Identifier: Apache-2.0
//! The golden HTTP exchange format: one JSON object per line.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// A message body: `body` when it is UTF-8 text, `body_b64` otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_b64: Option<String>,
}

impl Payload {
    /// The payload that stores `bytes`.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self {
                body: Some(text.to_owned()),
                body_b64: None,
            },
            Err(_) => Self {
                body: None,
                body_b64: Some(STANDARD.encode(bytes)),
            },
        }
    }

    /// The stored bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        match (&self.body, &self.body_b64) {
            (Some(text), None) => Ok(text.clone().into_bytes()),
            (None, Some(encoded)) => STANDARD.decode(encoded).context("body_b64"),
            (None, None) => Ok(Vec::new()),
            (Some(_), Some(_)) => anyhow::bail!("both body and body_b64 are present"),
        }
    }
}

/// A recorded request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedRequest {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    #[serde(flatten)]
    pub payload: Payload,
}

fn complete_default() -> bool {
    true
}

/// A recorded response. `complete` is false when the client stopped reading early.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    #[serde(flatten)]
    pub payload: Payload,
    #[serde(default = "complete_default")]
    pub complete: bool,
}

/// One request with the response the reference server gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    pub test: String,
    pub seq: u32,
    pub request: RecordedRequest,
    pub response: RecordedResponse,
}

/// Parse a JSONL document; `origin` names it in errors.
pub fn parse_jsonl(text: &str, origin: &str) -> Result<Vec<Exchange>> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).with_context(|| format!("{origin}:{}", index + 1))
        })
        .collect()
}

/// Load one `.jsonl` file, or every `.jsonl` file of a directory in name order.
pub fn load(path: &Path) -> Result<Vec<Exchange>> {
    let mut files: Vec<PathBuf> = if path.is_dir() {
        std::fs::read_dir(path)
            .with_context(|| path.display().to_string())?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|file| file.extension().is_some_and(|ext| ext == "jsonl"))
            .collect()
    } else {
        vec![path.to_path_buf()]
    };
    files.sort();
    let mut exchanges = Vec::new();
    for file in files {
        let origin = file.display().to_string();
        let text = std::fs::read_to_string(&file).with_context(|| origin.clone())?;
        exchanges.extend(parse_jsonl(&text, &origin)?);
    }
    Ok(exchanges)
}
