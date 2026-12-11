// SPDX-License-Identifier: Apache-2.0
//! Replays the mlx-lm goldens through the safe wrapper.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::thread;

use common::{golden, greedy, records, start, step_one, tokens};
use omlx_engine::{Dtype, Engine, EngineInfo, Error, Finish, RuntimeConfig, SeqParams};
use serde_json::Value;

fn finish_of(value: &Value) -> Option<Finish> {
    match value.as_str() {
        None => None,
        Some("stop") => Some(Finish::Stop),
        Some("length") => Some(Finish::Length),
        Some(other) => panic!("unknown finish reason {other}"),
    }
}

#[test]
fn describes_the_loaded_model() {
    let engine = Engine::load(&golden("model")).unwrap();
    assert_eq!(
        engine.info(),
        EngineInfo {
            vocab_size: 64,
            num_layers: 2,
            hidden_size: 32,
            num_kv_heads: 2,
            head_dim: 8,
            kv_dtype: Dtype::Float32,
            kv_bytes_per_token: 256,
        }
    );
    assert_eq!(omlx_engine::abi_version(), 0);
    omlx_engine::init_runtime(RuntimeConfig::default()).unwrap();
    assert!(omlx_engine::memory_stats().unwrap().active_bytes >= 82560);
}

#[test]
fn greedy_tokens_and_logprobs_match_mlx_lm() {
    let golden_record = &records("greedy.jsonl")[0];
    let prompt = tokens(&golden_record["prompt"]);
    let want = tokens(&golden_record["tokens"]);
    let want_logprobs = golden_record["logprobs"].as_array().unwrap();
    assert_eq!(want.len(), 80);
    assert_eq!(want_logprobs.len(), 4);

    let mut engine = Engine::load(&golden("model")).unwrap();
    let sequence = engine.new_sequence(&greedy(80)).unwrap();
    let uid = start(&mut engine, sequence, &prompt);
    assert_eq!(engine.batch_len(), 1);
    for (i, want_token) in want.iter().enumerate() {
        let events = engine.decode_step().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].uid, uid);
        assert_eq!(events[0].token, *want_token);
        assert_eq!(events[0].cache_tokens as usize, prompt.len() + i + 1);
        let last = i + 1 == want.len();
        assert_eq!(events[0].finish, last.then_some(Finish::Length));
        assert_eq!(events[0].logprobs.len(), 64);
        if let Some(expected) = want_logprobs.get(i) {
            for (got, expected) in events[0].logprobs.iter().zip(expected.as_array().unwrap()) {
                assert!((f64::from(*got) - expected.as_f64().unwrap()).abs() < 1e-4);
            }
        }
    }
    assert_eq!(engine.batch_len(), 0);
    assert!(engine.decode_step().unwrap().is_empty());
    drop(engine.remove(uid).unwrap());
    assert_eq!(
        engine.remove(uid).err(),
        Some(Error::Invalid("uid is not held by this engine".to_owned()))
    );
}

#[test]
fn staggered_batch_matches_batch_generator() {
    let mut engine = Engine::load(&golden("model")).unwrap();
    let mut prompts = BTreeMap::new();
    let mut waiting = BTreeMap::new();
    let mut calls = 0;
    let mut steps_with_events = 0;
    let mut widest = 0;

    for record in records("batch.jsonl") {
        if record["record"] == "sequence" {
            let uid = record["uid"].as_u64().unwrap();
            let params = SeqParams {
                stop_tokens: tokens(&record["stop_tokens"]),
                ..greedy(u32::try_from(record["max_tokens"].as_u64().unwrap()).unwrap())
            };
            prompts.insert(uid, tokens(&record["prompt"]));
            waiting.insert(uid, engine.new_sequence(&params).unwrap());
            continue;
        }
        for uid in tokens(&record["remove"]) {
            drop(engine.remove(u64::from(uid)).unwrap());
        }
        let got: Vec<(u64, u32, Option<Finish>)> = engine
            .decode_step()
            .unwrap()
            .iter()
            .map(|event| (event.uid, event.token, event.finish))
            .collect();
        let want: Vec<(u64, u32, Option<Finish>)> = record["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| {
                (
                    event["uid"].as_u64().unwrap(),
                    u32::try_from(event["token"].as_u64().unwrap()).unwrap(),
                    finish_of(&event["finish"]),
                )
            })
            .collect();
        assert_eq!(got, want, "call {}", record["call"]);
        for uid in tokens(&record["insert"]) {
            let uid = u64::from(uid);
            let sequence = waiting.remove(&uid).unwrap();
            assert_eq!(start(&mut engine, sequence, &prompts[&uid]), uid);
        }
        calls += 1;
        steps_with_events += usize::from(!got.is_empty());
        widest = widest.max(got.len());
    }
    assert_eq!((calls, steps_with_events, widest), (84, 80, 3));
    assert!(waiting.is_empty());
}

#[test]
fn seeded_temperature_sampling_matches_the_reference_key_chain() {
    let golden_record = &records("sampled.jsonl")[0];
    let prompt = tokens(&golden_record["prompt"]);
    let want = tokens(&golden_record["tokens"]);
    assert_eq!(want.len(), 40);
    let params = SeqParams {
        temperature: golden_record["temperature"].as_f64().unwrap() as f32,
        seed: golden_record["seed"].as_u64().unwrap(),
        ..greedy(40)
    };

    let mut engine = Engine::load(&golden("model")).unwrap();
    for _run in 0..2 {
        let sequence = engine.new_sequence(&params).unwrap();
        start(&mut engine, sequence, &prompt);
        let got: Vec<u32> = (0..want.len()).map(|_| step_one(&mut engine).1).collect();
        assert_eq!(got, want);
    }
}

#[test]
fn engine_errors_carry_the_status_and_the_message() {
    let missing = tempfile::tempdir().unwrap();
    assert!(matches!(
        Engine::load(missing.path()),
        Err(Error::Invalid(_))
    ));

    let unsupported = tempfile::tempdir().unwrap();
    let config = fs::read_to_string(golden("model/config.json")).unwrap();
    fs::write(
        unsupported.path().join("config.json"),
        config.replace("\"llama\"", "\"qwen3\""),
    )
    .unwrap();
    assert_eq!(
        Engine::load(unsupported.path()).err(),
        Some(Error::Unsupported(
            "model_type qwen3 is not supported".to_owned()
        ))
    );

    let mut engine = Engine::load(&golden("model")).unwrap();
    assert_eq!(
        engine.new_sequence(&greedy(0)).err(),
        Some(Error::Invalid(
            "max_tokens must be greater than 0".to_owned()
        ))
    );
    let mut sequence = engine.new_sequence(&greedy(4)).unwrap();
    assert_eq!(
        sequence.prefill(&[1, 64]).err(),
        Some(Error::Invalid("token is out of range".to_owned()))
    );
    assert_eq!(
        engine.insert(sequence, 64).err(),
        Some(Error::Invalid("token is out of range".to_owned()))
    );
    assert_eq!(engine.batch_len(), 0);
}

#[test]
fn a_sequence_of_another_engine_is_rejected() {
    let mut first = Engine::load(&golden("model")).unwrap();
    let second = Engine::load(&golden("model")).unwrap();
    let foreign = second.new_sequence(&greedy(4)).unwrap();
    assert_eq!(
        first.insert(foreign, 1).err(),
        Some(Error::Invalid(
            "sequence belongs to another engine".to_owned()
        ))
    );
}

#[test]
fn dropping_the_engine_releases_rows_that_are_still_decoding() {
    let mut engine = Engine::load(&golden("model")).unwrap();
    let kept = engine.new_sequence(&greedy(8)).unwrap();
    for prompt in [[1u32, 2, 3], [4, 5, 6]] {
        let sequence = engine.new_sequence(&greedy(8)).unwrap();
        start(&mut engine, sequence, &prompt);
    }
    assert_eq!(engine.decode_step().unwrap().len(), 2);
    drop(engine);

    let mut kept = kept;
    assert_eq!(kept.prefill(&[7, 8]).unwrap(), 2);
}

#[test]
fn two_engine_threads_decode_at_the_same_time() {
    let golden_record = &records("greedy.jsonl")[0];
    let prompt = tokens(&golden_record["prompt"]);
    let want = tokens(&golden_record["tokens"]);
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let prompt = prompt.clone();
            thread::spawn(move || {
                let mut engine = Engine::load(&golden("model")).unwrap();
                let sequence = engine.new_sequence(&greedy(80)).unwrap();
                start(&mut engine, sequence, &prompt);
                (0..80)
                    .map(|_| step_one(&mut engine).1)
                    .collect::<Vec<u32>>()
            })
        })
        .collect();
    for worker in workers {
        assert_eq!(worker.join().unwrap(), want);
    }
}
