// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod net;
pub mod pyconv;
pub mod pyjson;
pub mod sections;
pub mod settings;
pub mod store;
pub mod validate;

pub use error::ConfigError;
pub use settings::{Loaded, Settings};
