// SPDX-License-Identifier: Apache-2.0
//! Golden access and decode helpers shared by the integration tests.

use std::fs;
use std::path::{Path, PathBuf};

use omlx_engine::{Engine, Finish, SeqParams, Sequence};
use serde_json::Value;

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/engine"
);

pub fn golden(name: &str) -> PathBuf {
    Path::new(GOLDENS).join(name)
}

pub fn records(name: &str) -> Vec<Value> {
    fs::read_to_string(golden(name))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

pub fn tokens(value: &Value) -> Vec<u32> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|token| u32::try_from(token.as_u64().unwrap()).unwrap())
        .collect()
}

pub fn greedy(max_tokens: u32) -> SeqParams {
    SeqParams {
        max_tokens,
        temperature: 0.0,
        seed: 0,
        stop_tokens: Vec::new(),
    }
}

/// Prefills all but the last prompt token and inserts the sequence with the last one.
pub fn start(engine: &mut Engine, mut sequence: Sequence, prompt: &[u32]) -> u64 {
    let (last, head) = prompt.split_last().unwrap();
    if !head.is_empty() {
        assert_eq!(sequence.prefill(head).unwrap() as usize, head.len());
    }
    engine.insert(sequence, *last).unwrap()
}

/// One step of a batch that holds a single row.
pub fn step_one(engine: &mut Engine) -> (u64, u32, Option<Finish>, u32) {
    let events = engine.decode_step().unwrap();
    assert_eq!(events.len(), 1);
    (
        events[0].uid,
        events[0].token,
        events[0].finish,
        events[0].cache_tokens,
    )
}
