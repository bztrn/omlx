// SPDX-License-Identifier: Apache-2.0
use std::path::PathBuf;

/// Errors raised while reading, validating or writing `settings.json`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The text is not JSON as Python's `json.loads` accepts it.
    #[error("invalid JSON at byte {offset}: {message}")]
    Json { message: String, offset: usize },
    /// The text is valid for `json.loads` but exceeds what this parser can
    /// represent; the file must be left untouched.
    #[error("unsupported JSON at byte {offset}: {limit}")]
    Unsupported { limit: &'static str, offset: usize },
    /// A value has a type or content for which `omlx/settings.py` raises.
    #[error("{context}: {message}")]
    Value { context: String, message: String },
    /// A file system operation failed.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl ConfigError {
    /// A `Value` error.
    pub fn value(context: impl Into<String>, message: impl Into<String>) -> Self {
        ConfigError::Value {
            context: context.into(),
            message: message.into(),
        }
    }

    /// An `Io` error for `path`.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        ConfigError::Io {
            path: path.into(),
            source,
        }
    }
}
