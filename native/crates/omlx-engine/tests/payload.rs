// SPDX-License-Identifier: Apache-2.0
//! Cache extract and restore through the safe wrapper.

mod common;

use std::thread;

use common::{golden, greedy, records, start, step_one, tokens};
use omlx_engine::{CACHE_END, Dtype, Engine, Error, Sequence, TensorView};

struct HostTensor {
    name: String,
    shape: Vec<u64>,
    data: Vec<u8>,
}

fn copy_out(sequence: &Sequence, begin: u32, end: u32) -> Vec<HostTensor> {
    let payload = sequence.extract(begin..end).unwrap();
    payload
        .tensors()
        .unwrap()
        .into_iter()
        .map(|tensor| {
            assert_eq!(tensor.dtype, Dtype::Float32);
            HostTensor {
                name: tensor.name.to_owned(),
                shape: tensor.shape,
                data: tensor.data.to_vec(),
            }
        })
        .collect()
}

fn views(block: &[HostTensor]) -> Vec<TensorView<'_>> {
    block
        .iter()
        .map(|tensor| TensorView {
            name: &tensor.name,
            dtype: Dtype::Float32,
            shape: tensor.shape.clone(),
            data: &tensor.data,
        })
        .collect()
}

#[test]
fn extract_then_restore_continues_with_identical_tokens() {
    let golden_record = &records("greedy.jsonl")[0];
    let prompt = tokens(&golden_record["prompt"]);
    let want = tokens(&golden_record["tokens"]);

    let mut engine = Engine::load(&golden("model")).unwrap();
    let first = engine.new_sequence(&greedy(80)).unwrap();
    let uid = start(&mut engine, first, &prompt);
    let mut held = 0;
    for want_token in &want[..8] {
        let (_, token, _, cache_tokens) = step_one(&mut engine);
        assert_eq!(token, *want_token);
        held = cache_tokens;
    }
    assert_eq!(held, 14);
    let first = engine.remove(uid).unwrap();
    assert_eq!(engine.batch_len(), 0);

    let head = copy_out(&first, 0, 5);
    let tail = copy_out(&first, 5, held - 1);
    let names: Vec<&str> = head.iter().map(|tensor| tensor.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "layers.0.keys",
            "layers.0.values",
            "layers.1.keys",
            "layers.1.values"
        ]
    );
    assert_eq!(head[0].shape, [1, 2, 5, 8]);
    assert_eq!(tail[3].shape, [1, 2, 8, 8]);
    assert_eq!(tail[3].data.len(), 512);
    drop(first);

    let mut second = engine.new_sequence(&greedy(72)).unwrap();
    second.restore(&[&views(&head), &views(&tail)]).unwrap();
    let second_uid = engine.insert(second, want[7]).unwrap();
    for (i, want_token) in want.iter().enumerate().skip(8) {
        let (uid, token, _, cache_tokens) = step_one(&mut engine);
        assert_eq!(uid, second_uid);
        assert_eq!(token, *want_token);
        assert_eq!(cache_tokens as usize, prompt.len() + i + 1);
    }
}

#[test]
fn a_block_that_does_not_fit_the_model_is_cache_corrupt() {
    let engine = Engine::load(&golden("model")).unwrap();
    let mut source = engine.new_sequence(&greedy(4)).unwrap();
    assert_eq!(source.prefill(&[1, 2, 3]).unwrap(), 3);
    let block = copy_out(&source, 0, CACHE_END);
    assert_eq!(block[0].shape, [1, 2, 3, 8]);

    let mut target = engine.new_sequence(&greedy(4)).unwrap();
    let mut short = views(&block);
    short[1].data = &short[1].data[..40];
    assert_eq!(
        target.restore(&[&short]).err(),
        Some(Error::CacheCorrupt(
            "cache block has the wrong byte size".to_owned()
        ))
    );
    let mut wrong_dtype = views(&block);
    wrong_dtype[0].dtype = Dtype::Float16;
    assert_eq!(
        target.restore(&[&wrong_dtype]).err(),
        Some(Error::CacheCorrupt(
            "cache block has the wrong dtype".to_owned()
        ))
    );
    let mut deep = views(&block);
    deep[0].shape = vec![1; 9];
    assert_eq!(
        target.restore(&[&deep]).err(),
        Some(Error::CacheCorrupt(
            "cache block has too many dimensions".to_owned()
        ))
    );

    target.restore(&[&views(&block)]).unwrap();
    let restored = copy_out(&target, 0, CACHE_END);
    for (got, want) in restored.iter().zip(&block) {
        assert_eq!(got.data, want.data);
    }
}

#[test]
fn a_payload_moves_to_another_thread_and_outlives_the_engine() {
    let engine = Engine::load(&golden("model")).unwrap();
    let mut sequence = engine.new_sequence(&greedy(4)).unwrap();
    assert_eq!(sequence.prefill(&[1, 2, 3, 4]).unwrap(), 4);
    let payload = sequence.extract(0..CACHE_END).unwrap();
    drop(sequence);
    drop(engine);

    let bytes = thread::spawn(move || {
        let tensors = payload.tensors().unwrap();
        tensors
            .iter()
            .map(|tensor| tensor.data.len())
            .sum::<usize>()
    })
    .join()
    .unwrap();
    assert_eq!(bytes, 1024);
}

#[test]
fn a_range_outside_the_cache_is_invalid() {
    let engine = Engine::load(&golden("model")).unwrap();
    let mut sequence = engine.new_sequence(&greedy(4)).unwrap();
    let outside = Some(Error::Invalid(
        "token range is outside the cache".to_owned(),
    ));
    assert_eq!(sequence.extract(0..1).err(), outside);
    assert_eq!(sequence.prefill(&[1, 2]).unwrap(), 2);
    assert_eq!(sequence.extract(1..1).err(), outside);
    assert_eq!(sequence.extract(0..3).err(), outside);
    let payload = sequence.extract(1..CACHE_END).unwrap();
    let shapes: Vec<Vec<u64>> = payload
        .tensors()
        .unwrap()
        .into_iter()
        .map(|tensor| tensor.shape)
        .collect();
    assert_eq!(shapes, vec![vec![1, 2, 1, 8]; 4]);
}
