// SPDX-License-Identifier: Apache-2.0
//! Engine Worker Protocol v1: wire types, client, server helpers and a fake host.

pub mod client;
pub mod fake;
pub mod server;
pub mod sse;
pub mod types;

/// The JSON Schema of every EWP v1 message, as committed under `docs/ewp`.
pub const SCHEMA_JSON: &str = include_str!("../../../../docs/ewp/ewp-v1.schema.json");
