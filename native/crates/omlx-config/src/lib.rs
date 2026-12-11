// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod pyconv;
pub mod pyjson;

pub use error::ConfigError;
