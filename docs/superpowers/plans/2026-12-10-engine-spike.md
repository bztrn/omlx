# Engine Spike Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `omlx_engine.h` v0 and a C++20 `llama`-type decoder with a KV cache and batched decode on the MLX C++ API (CPU wheel `libmlx`), wrap it in the Rust crates `omlx-engine-sys` and `omlx-engine`, and prove token parity with mlx-lm (exit criterion E9 of the design spec).

**Architecture:** A Python oracle (`tests/conformance/extract/engine_oracle.py`) builds two tiny random `llama` checkpoints and records logits, greedy ids, a seeded temperature run and a staggered `BatchGenerator` trace from the pinned mlx-lm into `tests/conformance/goldens/unit/engine/`. `native/engine` is a CMake static library: a strict JSON reader for `config.json`, a minimal `nn` layer set, `KVCache`/`BatchKVCache` with mlx-lm's layout (right-aligned rows, 256-token growth, left-padding mask), a `LlamaModel`, a `DecodeBatch` that mirrors mlx-lm's `GenerationBatch` (one sampled token held per row, insert and remove between steps), and the C ABI in `src/engine.cpp` that turns every exception into an `omlx_status` and checks the engine thread on each call. `omlx-engine-sys` drives that CMake build from `build.rs` and declares the ABI by hand; `omlx-engine` wraps it in `!Send` handles (`Rc`), a `Send` `Payload`, and a typed `Error`. C++ tests and Rust integration tests replay the same goldens.

**Tech Stack:** C++20 (gcc 13 default compiler; clang 18 also builds it), C11 for the ABI check, CMake 3.28 (`cmake_minimum_required(VERSION 3.24)`), Ninja; MLX C++ API from `mlx[cpu]==0.32.5` (`find_package(MLX CONFIG)`, target `mlx`, `libmlx.so`); Python 3.12 reference env with mlx-lm 0.32.3.dev8 and numpy; Rust 1.97 edition 2024 with the workspace crates `cmake 0.1`, `libc 0.2`, `serde 1`, `serde_json 1` (preserve_order), `thiserror 2`, `tempfile 3.27`.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (sections 8 (B5), 10, 10.1 (R1, R6), 11; decision D9; exit criterion E9). Track definition: `.superpowers/tracks.md`, "Track E: engine spike".

## Global Constraints

Repository and machine rules (from `.superpowers/tracks.md`), binding on every task:

- Machine: Linux x86_64, 4 cores, no Metal. Rust 1.97, edition 2024; the workspace declares `rust-version = "1.90"`. gcc 13 (`c++`/`cc` resolve to it), clang 18 (its ASan runtime is not installed: sanitizer builds use gcc), cmake 3.28, ninja.
- Python reference env: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12, `mlx[cpu]==0.32.5`, mlx-lm 0.32.3.dev8, numpy, pytest, ruff). `omlx` is not installed in it: run Python from the worktree root.
- MLX for CMake and Cargo, exported in every shell that builds native code: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx`. CMake finds `MLXConfig.cmake` through `MLX_ROOT` (policy CMP0074); `CMAKE_PREFIX_PATH` pointing at the same directory works too.
- C++ build and tests, from the worktree root: `cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`. `native/engine/build/` is ignored by the root `.gitignore` (`build/`); never commit it.
- Sanitizer build: `cmake -S native/engine -B native/engine/build/san -G Ninja -DCMAKE_BUILD_TYPE=Debug -DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++ -DOMLX_ENGINE_SANITIZE=ON && ninja -C native/engine/build/san -j2 && ctest --test-dir native/engine/build/san --output-on-failure`.
- Pytest: from the worktree root, `python -m pytest -p no:cacheprovider -n 0 <files>`. Ruff: `ruff check <files> && ruff format --check <files>` (config in `pyproject.toml`; the deprecation warning about top-level linter settings is pre-existing).
- Cargo: from `<worktree>/native`, always with `CARGO_BUILD_JOBS=2` and `MLX_ROOT` exported. `omlx-engine-sys` and `omlx-engine` are workspace members but not default members, so plain `cargo build` never needs MLX; build them with `-p`.
- huggingface.co is blocked; never download a model. The oracle builds its models locally. Use Context7 for crate APIs; versions are pinned in `native/Cargo.toml`.
- SPDX header on every new source file: `// SPDX-License-Identifier: Apache-2.0` (C++, Rust), `/* SPDX-License-Identifier: Apache-2.0 */` (C), `# SPDX-License-Identifier: Apache-2.0` (Python, CMake, TOML).
- No TODO or FIXME, no commented-out code, no debug prints. Comments only for non-obvious invariants, one or two lines, ASCII punctuation. Doc comments only on public items.
- Tests assert exact observable values. No sleep-based waits.
- Do not skip, loosen or delete existing Python tests. Do not reformat lines you did not change.
- No `OMLX_*` environment variable that switches behaviour. (`OMLX_ENGINE_BUILD_TESTS`, `OMLX_ENGINE_SANITIZE` and `OMLX_GOLDEN_DIR` are CMake options and a compile definition, not environment variables.)
- Port behaviour; write original code. The C++ mirrors mlx-lm's semantics (`mlx_lm.models.llama`, `mlx_lm.models.cache.KVCache`/`BatchKVCache`, `mlx_lm.generate.BatchGenerator`), it does not copy its source.
- Rust: `cargo fmt` clean and `cargo clippy --all-targets -- -D warnings` clean for both crates; no `unwrap()` or `expect()` outside tests and `main`/`build.rs`; `unsafe` only in `omlx-engine-sys` and `omlx-engine`, each block with a `// SAFETY:` line in `omlx-engine`.
- New dependencies: none. Both crate manifests already declare what they need at the base commit (`omlx-engine-sys`: libc, build-dep cmake; `omlx-engine`: omlx-engine-sys, serde, serde_json, thiserror, dev-dep tempfile). Task 7 adds the manifest key `links = "omlx_engine"`.
- Goldens: `tests/conformance/extract/engine_oracle.py --out DIR` writes deterministic files (sorted JSON keys, no timestamps, no absolute paths); `tests/conformance/test_extract_engine_oracle.py` re-runs it into a temp dir and asserts byte-identical output. C++ tests find goldens through the compile definition `OMLX_GOLDEN_DIR`; Rust tests through `concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/conformance/goldens/unit/engine")`.
- ABI discipline (design B5, R6): opaque handles; every function returns `omlx_status` except `omlx_abi_version`, `omlx_last_error` and `omlx_payload_release`; no exception crosses; every struct starts with `uint32_t struct_size` and a smaller value is `OMLX_E_INVALID`; the loading thread is the engine thread and every engine or sequence call checks it (`OMLX_E_WRONG_THREAD`). v0 declares only what is implemented: runtime init and memory, engine load/describe/free, sequence new/free, prefill, batch insert, decode step, batch remove, cache extract/restore with in-memory payloads. Grammar and embed are not declared.

Owned paths (touch nothing else; `.superpowers/` is git-excluded scratch for this track):

- `native/engine/**`
- `native/crates/omlx-engine-sys/**`, `native/crates/omlx-engine/**`
- `tests/conformance/extract/engine_oracle.py`, `tests/conformance/test_extract_engine_oracle.py`
- `tests/conformance/goldens/unit/engine/**`
- Workspace for notes and the exit results: `.superpowers/sdd/engine-spike/`

`native/Cargo.lock`: at the base commit it already lists `omlx-engine` and `omlx-engine-sys` with their dependencies (`cmake 0.1.58`, `libc`), so cargo does not need to change it. Never `git add native/Cargo.lock`; if a cargo command rewrites it, leave it unstaged and Task 10 reports its state.

Existing state at the base commit (the head of `claude/native-rewrite` when the chain starts; `d601931` at planning time, where a replay of this whole plan built and passed every step): `native/engine/` does not exist in git (only untracked empty directories may exist in a checkout). `native/crates/omlx-engine-sys` and `native/crates/omlx-engine` each hold `Cargo.toml` and a `src/lib.rs` with the SPDX line and a one-line crate doc comment. `tests/conformance/__init__.py`, `tests/conformance/extract/` (with other tracks' extractors) and `tests/conformance/goldens/unit/` exist; `tests/conformance/goldens/unit/engine/` does not. The paths of this plan do not collide with other tracks' files.

Commit trailer for every commit in this plan (append after a blank line):

```
Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
```

## Review Focus

The five failure modes most likely to slip past the golden replays, each with a dedicated test in the task that owns the code:

1. **Greedy and sampled rows in the same batch.** `DecodeBatch::sample` takes a fast path only when every row is greedy; a mixed batch must still give each sampled row its own key chain and leave greedy rows at argmax. Test: `test_engine_parity.cpp` `mixed_greedy_and_sampled_rows_keep_their_own_tokens` (Task 5): a greedy and a seeded row decode together and each reproduces its single-sequence golden.
2. **Sharded checkpoints.** Real models ship `model-00001-of-0000N.safetensors` plus `model.safetensors.index.json`. The loader must merge every `model*.safetensors` and ignore the index. Test: `test_llama.cpp` `sharded_weights_load_like_one_file` (Task 4): a two-shard copy of the golden model gives bit-identical logits.
3. **Half-precision weights.** The cache dtype follows the weights; `kv_bytes_per_token`, payload dtype and byte sizes must follow it, and restore must refuse a block whose dtype differs. Test: `test_engine_contract.cpp` `half_precision_models_keep_their_cache_dtype` (Task 6), for float16 and bfloat16.
4. **Two engines on two threads at once.** The front door will run one engine thread per model. Test: `native/crates/omlx-engine/tests/engine.rs` `two_engine_threads_decode_at_the_same_time` (Task 8): two threads each load and decode 80 greedy tokens concurrently and both match the golden.
5. **Teardown order.** Dropping an `Engine` while rows still decode, sequences that outlive their engine, and payloads released on another thread after the engine is gone must neither leak nor touch freed memory. Tests: `dropping_the_engine_releases_rows_that_are_still_decoding` (Task 8), `a_payload_moves_to_another_thread_and_outlives_the_engine` (Task 9), `payloads_outlive_the_engine_on_another_thread` (Task 6), all also run under ASan and UBSan for the C++ side (Task 6).

## Tasks

| # | Title | Purpose |
|---|---|---|
| 1 | mlx-lm oracle and engine goldens | Tiny random `llama` checkpoints plus logits, greedy, sampled and staggered-batch goldens from mlx-lm, with a byte-identity pytest |
| 2 | Engine library skeleton: C ABI header, errors, JSON | CMake project, `omlx_engine.h` v0, status/exception guard, strict JSON reader, test harness |
| 3 | nn layers and KV caches | `Linear`, `Embedding`, `RMSNorm`, `RoPE`; `KVCache` and `BatchKVCache` with mlx-lm's layout, extend, filter, extract |
| 4 | Llama decoder | `LlamaConfig::from_json`, safetensors loading, forward pass; logits within 1e-4 of mlx-lm |
| 5 | Decode batch and the C ABI core | `DecodeBatch` and `engine.cpp` (runtime, load, describe, sequences, prefill, insert, step, remove); greedy, batch and sampled parity; C11 header check |
| 6 | Cache extract and restore, contract tests, sanitizers | In-memory payloads, restore validation, ABI contract tests, ASan/UBSan run |
| 7 | omlx-engine-sys | `build.rs` driving CMake, hand-written `extern "C"` declarations, layout and thread tests |
| 8 | omlx-engine safe wrapper | `Engine`, `Sequence`, `TokenEvent`, `Error`, runtime functions; golden replays through safe Rust |
| 9 | omlx-engine payloads | `Payload`, `TensorView`, `Sequence::extract`/`restore`; restore parity and corrupt blocks |
| 10 | Exit check (E9) | Run every exit criterion and record the results |

---

### Task 1: mlx-lm oracle and engine goldens

**Model:** sonnet
**Chain:** engine
**Depends on:** none

**Files:**
- Create: `tests/conformance/extract/engine_oracle.py`
- Create: `tests/conformance/test_extract_engine_oracle.py`
- Create (generated by the extractor, committed): `tests/conformance/goldens/unit/engine/{batch,greedy,logits,sampled}.jsonl`, `tests/conformance/goldens/unit/engine/model/{config.json,model.safetensors}`, `tests/conformance/goldens/unit/engine/model_untied/{config.json,model.safetensors}`

**Interfaces:**
- Consumes: the pinned mlx-lm (`mlx_lm.models.llama`, `mlx_lm.generate.BatchGenerator`, `StopSequences`, `mlx_lm.models.cache.make_prompt_cache`, `mlx_lm.utils.load_model`).
- Produces (read by Tasks 3 to 9; the formats are fixed here):
  - `model/`: tied-embedding `llama`, hidden 32, 2 layers, 4 heads, 2 KV heads, head_dim 8, vocab 64, float32. `model_untied/`: 1 layer, hidden 24, 2 heads (no GQA), head_dim 8, vocab 48, traditional RoPE with theta 500 and linear scaling factor 2, attention and MLP biases, separate `lm_head`.
  - `logits.jsonl`: 4 records, in order `(model, prefill)`, `(model, decode)`, `(model_untied, prefill)`, `(model_untied, decode)`. Prefill: `{"case":"prefill","model":<dir>,"tokens":[12 ids],"logits":[vocab floats of the last position]}`. Decode: `{"case":"decode","model":<dir>,"prefill":[11 ids],"steps":[{"token":id,"logits":[vocab floats]} x 8]}`; each step feeds `token` after the cached prefix (the first step feeds the 12th prompt token).
  - `greedy.jsonl`: one record `{"model","prompt":[1,5,9,2,33,7],"max_tokens":80,"tokens":[80 ids],"finish":"length","logprobs":[4 rows of 64 floats]}`; the first 4 output tokens' log-probabilities.
  - `sampled.jsonl`: one record `{"model","prompt":[8,44,13,2,57],"temperature":0.8,"seed":1234,"tokens":[40 ids]}`; per token: `key, sub = split(key)`, `categorical(logprobs / T, key=sub)`.
  - `batch.jsonl`: 5 `{"record":"sequence","uid","prompt","max_tokens","stop_tokens"}` records, then 84 `{"record":"call","call","remove":[uids],"insert":[uids],"events":[{"uid","token","finish":null|"stop"|"length"}]}` records. Per call: remove the listed uids, then call `next()` (the events), then insert the listed uids (prefill all but the last prompt token, insert with the last one).

- [ ] **Step 1: Write the failing test**

Create `tests/conformance/test_extract_engine_oracle.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The committed engine goldens equal a fresh run of the mlx-lm oracle."""

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
EXTRACTOR = REPO / "tests" / "conformance" / "extract" / "engine_oracle.py"
GOLDENS = REPO / "tests" / "conformance" / "goldens" / "unit" / "engine"

EXPECTED_FILES = [
    "batch.jsonl",
    "greedy.jsonl",
    "logits.jsonl",
    "model/config.json",
    "model/model.safetensors",
    "model_untied/config.json",
    "model_untied/model.safetensors",
    "sampled.jsonl",
]


def _files(root: Path) -> list[str]:
    return sorted(
        p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()
    )


def _records(name: str) -> list[dict]:
    return [json.loads(line) for line in (GOLDENS / name).read_text().splitlines()]


def test_committed_goldens_match_a_fresh_extraction(tmp_path):
    # A subprocess keeps mlx-lm unpatched: importing omlx replaces its batch classes.
    subprocess.run(
        [sys.executable, str(EXTRACTOR), "--out", str(tmp_path)], check=True, cwd=REPO
    )
    assert _files(GOLDENS) == EXPECTED_FILES
    assert _files(tmp_path) == EXPECTED_FILES
    for name in EXPECTED_FILES:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_batch_trace_exercises_staggered_insert_remove_stop_and_length():
    records = _records("batch.jsonl")
    sequences = [r for r in records if r["record"] == "sequence"]
    calls = [r for r in records if r["record"] == "call"]
    assert [s["uid"] for s in sequences] == [0, 1, 2, 3, 4]
    assert [len(s["prompt"]) for s in sequences] == [9, 1, 14, 5, 20]
    assert [s["stop_tokens"] for s in sequences] == [[], [], [], [0], []]
    assert [c["call"] for c in calls] == list(range(84))
    assert {c["call"]: c["insert"] for c in calls if c["insert"]} == {
        0: [0],
        3: [1],
        7: [2],
        45: [3],
        46: [4],
    }
    assert {c["call"]: c["remove"] for c in calls if c["remove"]} == {40: [2]}
    finishes = {
        (c["call"], e["uid"]): e["finish"]
        for c in calls
        for e in c["events"]
        if e["finish"]
    }
    assert finishes == {
        (33, 1): "length",
        (55, 3): "stop",
        (58, 4): "length",
        (80, 0): "length",
    }
    assert sum(1 for c in calls if c["events"]) == 80
    assert max(len(c["events"]) for c in calls) == 3
    assert calls[-1]["events"] == []


def test_single_sequence_goldens_have_the_recorded_shape():
    (greedy,) = _records("greedy.jsonl")
    assert greedy["prompt"] == [1, 5, 9, 2, 33, 7]
    assert greedy["tokens"][:10] == [3, 63, 59, 29, 6, 52, 48, 53, 18, 7]
    assert (len(greedy["tokens"]), greedy["finish"]) == (80, "length")
    assert [len(row) for row in greedy["logprobs"]] == [64, 64, 64, 64]

    (sampled,) = _records("sampled.jsonl")
    assert (sampled["seed"], sampled["temperature"]) == (1234, 0.8)
    assert sampled["tokens"][:8] == [37, 57, 13, 52, 56, 0, 5, 47]
    assert len(sampled["tokens"]) == 40

    logits = _records("logits.jsonl")
    assert [(r["model"], r["case"]) for r in logits] == [
        ("model", "prefill"),
        ("model", "decode"),
        ("model_untied", "prefill"),
        ("model_untied", "decode"),
    ]
    assert [len(r["logits"]) for r in logits if r["case"] == "prefill"] == [64, 48]
    assert [len(r["steps"]) for r in logits if r["case"] == "decode"] == [8, 8]
```

- [ ] **Step 2: Run it to verify it fails**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_engine_oracle.py`
Expected: `3 failed` (the extractor script and the goldens do not exist: `CalledProcessError` for the first test, `FileNotFoundError` for the other two).

- [ ] **Step 3: Write the extractor**

Create `tests/conformance/extract/engine_oracle.py`. The batch trace, prompts and seeds are fixed; `_check_margin` makes the extractor exit when a top-2 margin falls below 5e-3, so a golden never depends on a near tie.

```python
# SPDX-License-Identifier: Apache-2.0
"""Record the mlx-lm reference for the native engine.

Builds two tiny random ``llama`` models and records, from the pinned mlx-lm,
single-sequence logits, greedy token ids, a staggered ``BatchGenerator`` run
and a seeded temperature run. The output is deterministic.

Usage: python tests/conformance/extract/engine_oracle.py --out DIR
"""

import argparse
import json
import struct
from pathlib import Path

import mlx.core as mx
import numpy as np
from mlx.utils import tree_flatten
from mlx_lm.generate import BatchGenerator, StopSequences
from mlx_lm.models import llama
from mlx_lm.models.cache import make_prompt_cache
from mlx_lm.utils import load_model

MODELS = {
    "model": {
        "seed": 4,
        "config": {
            "model_type": "llama",
            "hidden_size": 32,
            "num_hidden_layers": 2,
            "intermediate_size": 64,
            "num_attention_heads": 4,
            "num_key_value_heads": 2,
            "rms_norm_eps": 1e-05,
            "vocab_size": 64,
            "rope_theta": 10000.0,
            "tie_word_embeddings": True,
        },
    },
    "model_untied": {
        "seed": 1,
        "config": {
            "model_type": "llama",
            "hidden_size": 24,
            "num_hidden_layers": 1,
            "intermediate_size": 40,
            "num_attention_heads": 2,
            "head_dim": 8,
            "rms_norm_eps": 1e-06,
            "vocab_size": 48,
            "rope_theta": 500.0,
            "rope_traditional": True,
            "rope_scaling": {"type": "linear", "factor": 2.0},
            "attention_bias": True,
            "mlp_bias": True,
            "tie_word_embeddings": False,
        },
    },
}
WEIGHT_SCALE = 0.5
MIN_MARGIN = 5e-3

LOGITS_PROMPT = [3, 17, 42, 9, 9, 28, 45, 6, 33, 12, 40, 1]
LOGITS_DECODE_STEPS = 8
GREEDY_PROMPT = [1, 5, 9, 2, 33, 7]
GREEDY_MAX_TOKENS = 80
GREEDY_LOGPROB_STEPS = 4
SAMPLED_PROMPT = [8, 44, 13, 2, 57]
SAMPLED_TEMPERATURE = 0.8
SAMPLED_SEED = 1234
SAMPLED_TOKENS = 40

LONG_PROMPT = [7, 7, 7, 19, 2, 54, 36, 21, 10, 3, 3, 47, 29, 13, 58, 6, 40, 22, 9, 1]
BATCH_CALLS = 84
BATCH_SEQUENCES = [
    {"insert_before": 0, "prompt": [1, 5, 9, 2, 33, 7, 20, 41, 3], "max_tokens": 80},
    {"insert_before": 3, "prompt": [11], "max_tokens": 30},
    {
        "insert_before": 7,
        "prompt": [4, 8, 15, 16, 23, 42, 4, 8, 15, 16, 23, 42, 50, 2],
        "max_tokens": 100,
        "remove_before": 40,
    },
    {
        "insert_before": 45,
        "prompt": [62, 0, 31, 31, 5],
        "max_tokens": 100,
        "stop_after": 9,
    },
    {
        "insert_before": 46,
        "prompt": LONG_PROMPT,
        "max_tokens": 12,
    },
]


def _write_safetensors(path: Path, tensors: dict) -> None:
    header = {"__metadata__": {"format": "mlx"}}
    offset = 0
    for name in sorted(tensors):
        nbytes = tensors[name].nbytes
        header[name] = {
            "dtype": "F32",
            "shape": list(tensors[name].shape),
            "data_offsets": [offset, offset + nbytes],
        }
        offset += nbytes
    text = json.dumps(header, sort_keys=True, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 8)
    with open(path, "wb") as f:
        f.write(struct.pack("<Q", len(text)))
        f.write(text)
        for name in sorted(tensors):
            f.write(tensors[name].tobytes())


def build_model(out: Path, spec: dict) -> None:
    """Write config.json and model.safetensors for one tiny model."""
    out.mkdir(parents=True, exist_ok=True)
    model = llama.Model(llama.ModelArgs.from_dict(spec["config"]))
    rng = np.random.RandomState(spec["seed"])
    tensors = {}
    for name, value in sorted(tree_flatten(model.parameters())):
        noise = rng.standard_normal(value.shape).astype(np.float32)
        if name.endswith("norm.weight"):
            tensors[name] = (1.0 + 0.1 * noise).astype(np.float32)
        else:
            tensors[name] = (WEIGHT_SCALE * noise).astype(np.float32)
    _write_safetensors(out / "model.safetensors", tensors)
    (out / "config.json").write_text(
        json.dumps(spec["config"], indent=2, sort_keys=True) + "\n"
    )


def _floats(a: mx.array) -> list:
    return [float(x) for x in np.array(a, dtype=np.float32).reshape(-1)]


def _margin(scores: mx.array) -> float:
    top = np.sort(np.array(scores, dtype=np.float32).reshape(-1))[-2:]
    return float(top[1] - top[0])


def _check_margin(scores: mx.array, what: str) -> None:
    margin = _margin(scores)
    if margin < MIN_MARGIN:
        raise SystemExit(f"{what}: top-2 margin {margin} is below {MIN_MARGIN}")


def _prefilled_cache(model, tokens):
    cache = make_prompt_cache(model)
    if tokens:
        model(mx.array([tokens]), cache=cache)
        mx.eval([c.state for c in cache])
    return cache


def record_logits(name: str, model) -> list:
    """Raw logits of a full prompt and of cached single-token steps."""
    if max(LOGITS_PROMPT) >= model.args.vocab_size:
        raise SystemExit(f"{name}: LOGITS_PROMPT has a token outside the vocabulary")
    cache = make_prompt_cache(model)
    full = model(mx.array([LOGITS_PROMPT]), cache=cache)
    records = [
        {
            "model": name,
            "case": "prefill",
            "tokens": LOGITS_PROMPT,
            "logits": _floats(full[0, -1]),
        }
    ]
    cache = _prefilled_cache(model, LOGITS_PROMPT[:-1])
    token = LOGITS_PROMPT[-1]
    steps = []
    for _ in range(LOGITS_DECODE_STEPS):
        logits = model(mx.array([[token]]), cache=cache)[0, -1]
        _check_margin(logits, f"{name} decode logits")
        steps.append({"token": token, "logits": _floats(logits)})
        token = int(mx.argmax(logits))
    records.append(
        {
            "model": name,
            "case": "decode",
            "prefill": LOGITS_PROMPT[:-1],
            "steps": steps,
        }
    )
    return records


def record_greedy(name: str, model) -> dict:
    """Greedy ids of one sequence through BatchGenerator with external prefill."""
    generator = BatchGenerator(model, max_tokens=GREEDY_MAX_TOKENS)
    cache = _prefilled_cache(model, GREEDY_PROMPT[:-1])
    generator.insert([GREEDY_PROMPT[-1:]], caches=[cache])
    tokens, logprobs, finish = [], [], None
    while finish is None:
        _, responses = generator.next()
        for r in responses:
            _check_margin(r.logprobs, f"{name} greedy step {len(tokens)}")
            tokens.append(r.token)
            if len(logprobs) < GREEDY_LOGPROB_STEPS:
                logprobs.append(_floats(r.logprobs))
            finish = r.finish_reason
    generator.close()
    return {
        "model": name,
        "prompt": GREEDY_PROMPT,
        "max_tokens": GREEDY_MAX_TOKENS,
        "tokens": tokens,
        "finish": finish,
        "logprobs": logprobs,
    }


def record_sampled(name: str, model) -> dict:
    """Temperature sampling with an explicit key chain, one split per token."""
    cache = _prefilled_cache(model, SAMPLED_PROMPT[:-1])
    key = mx.random.key(SAMPLED_SEED)
    token = SAMPLED_PROMPT[-1]
    tokens = []
    for _ in range(SAMPLED_TOKENS):
        logits = model(mx.array([[token]]), cache=cache)[:, -1, :]
        logprobs = logits - mx.logsumexp(logits, axis=-1, keepdims=True)
        key, sub = mx.random.split(key)
        scaled = logprobs * (1.0 / SAMPLED_TEMPERATURE)
        sampled = mx.random.categorical(scaled, key=sub)
        _check_margin(
            scaled + mx.random.gumbel(scaled.shape, key=sub), f"{name} sampled"
        )
        token = int(sampled[0])
        tokens.append(token)
    return {
        "model": name,
        "prompt": SAMPLED_PROMPT,
        "temperature": SAMPLED_TEMPERATURE,
        "seed": SAMPLED_SEED,
        "tokens": tokens,
    }


def _stop_token(model, spec: dict) -> int:
    """The greedy token that the sequence emits at index ``stop_after``."""
    generator = BatchGenerator(model, max_tokens=spec["stop_after"] + 1)
    cache = _prefilled_cache(model, spec["prompt"][:-1])
    generator.insert([spec["prompt"][-1:]], caches=[cache])
    tokens = []
    while len(tokens) <= spec["stop_after"]:
        tokens.extend(r.token for r in generator.next()[1])
    generator.close()
    stop = tokens[spec["stop_after"]]
    if stop in tokens[: spec["stop_after"]]:
        raise SystemExit("stop token occurs before stop_after; change the prompt")
    return stop


def record_batch(name: str, model) -> list:
    """A BatchGenerator run with inserts and removes between calls to next()."""
    sequences = []
    for uid, spec in enumerate(BATCH_SEQUENCES):
        stop = [_stop_token(model, spec)] if "stop_after" in spec else []
        sequences.append(
            {
                "record": "sequence",
                "uid": uid,
                "prompt": spec["prompt"],
                "max_tokens": spec["max_tokens"],
                "stop_tokens": stop,
            }
        )
    generator = BatchGenerator(model)
    calls = []
    peak = 0
    for call in range(BATCH_CALLS):
        removed = [
            uid
            for uid, s in enumerate(BATCH_SEQUENCES)
            if s.get("remove_before") == call
        ]
        if removed:
            generator.remove(removed)
        inserted = [
            uid for uid, s in enumerate(BATCH_SEQUENCES) if s["insert_before"] == call
        ]
        for uid in inserted:
            seq = sequences[uid]
            cache = _prefilled_cache(model, seq["prompt"][:-1])
            (got,) = generator.insert(
                [seq["prompt"][-1:]],
                max_tokens=[seq["max_tokens"]],
                caches=[cache],
                stop_sequences=[StopSequences([[t] for t in seq["stop_tokens"]])],
            )
            if got != uid:
                raise SystemExit(f"BatchGenerator gave uid {got}, expected {uid}")
        _, responses = generator.next()
        events = []
        for r in responses:
            _check_margin(r.logprobs, f"{name} batch call {call} uid {r.uid}")
            events.append({"uid": r.uid, "token": r.token, "finish": r.finish_reason})
        peak = max(peak, len(events))
        calls.append(
            {
                "record": "call",
                "call": call,
                "remove": removed,
                "insert": inserted,
                "events": events,
            }
        )
    generator.close()
    finishes = {e["finish"] for c in calls for e in c["events"]}
    steps = sum(1 for c in calls if c["events"])
    if peak != 3 or steps < 64 or finishes != {None, "stop", "length"}:
        raise SystemExit(f"batch run is too weak: peak={peak} steps={steps} {finishes}")
    if calls[-1]["events"]:
        raise SystemExit("batch run did not drain; raise BATCH_CALLS")
    return sequences + calls


def _write_jsonl(path: Path, records: list) -> None:
    with open(path, "w") as f:
        for record in records:
            f.write(json.dumps(record, sort_keys=True) + "\n")


def extract(out: Path) -> None:
    """Write the models and every golden file under ``out``."""
    out.mkdir(parents=True, exist_ok=True)
    mx.set_default_device(mx.cpu)
    models = {}
    for name, spec in MODELS.items():
        build_model(out / name, spec)
        models[name], _ = load_model(out / name)
        mx.eval(models[name].parameters())
    logits = []
    for name, model in models.items():
        logits.extend(record_logits(name, model))
    _write_jsonl(out / "logits.jsonl", logits)
    _write_jsonl(out / "greedy.jsonl", [record_greedy("model", models["model"])])
    _write_jsonl(out / "sampled.jsonl", [record_sampled("model", models["model"])])
    _write_jsonl(out / "batch.jsonl", record_batch("model", models["model"]))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    extract(parser.parse_args().out)


if __name__ == "__main__":
    main()
```

- [ ] **Step 4: Generate the goldens**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python tests/conformance/extract/engine_oracle.py --out tests/conformance/goldens/unit/engine && sha256sum tests/conformance/goldens/unit/engine/*.jsonl tests/conformance/goldens/unit/engine/*/*`
Expected: no output from the extractor, then exactly:

```
15a1893a4c8b8b01ccfe06051aabbd804e04afc27049b38672608404f77f7529  tests/conformance/goldens/unit/engine/batch.jsonl
9acde417d5cdbd7de3a7f80da6b4a1c4886a3fe42f8517b1334171e97e3fb420  tests/conformance/goldens/unit/engine/greedy.jsonl
ad057fea8705805567a2f371cc83a7ae9d98be92830ae1d546ab8b08402318bc  tests/conformance/goldens/unit/engine/logits.jsonl
12d32258cb3cce9c8023f383f2cc392d414ecd027acd541957435addd635c4a5  tests/conformance/goldens/unit/engine/sampled.jsonl
69f30966236a1685dc9a9366e3622c80f58e793351da00aa7578bf04955f5166  tests/conformance/goldens/unit/engine/model/config.json
f85209893c32bbd34b31180d8d26c62c5b0b8829c8fd749ba023cce72d2fbfa6  tests/conformance/goldens/unit/engine/model/model.safetensors
76082d078ca15ae7c41dd36eb173fae836d8a557450334d66de8a2e335390245  tests/conformance/goldens/unit/engine/model_untied/config.json
b6e0b5792c8b610b5a65068441b6005e0c433562f48ec1b71a6cc69956bbf067  tests/conformance/goldens/unit/engine/model_untied/model.safetensors
```

A different hash means the reference environment differs from the pinned one; stop and report it.

- [ ] **Step 5: Run the tests and the linters**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_engine_oracle.py && ruff check tests/conformance/extract/engine_oracle.py tests/conformance/test_extract_engine_oracle.py && ruff format --check tests/conformance/extract/engine_oracle.py tests/conformance/test_extract_engine_oracle.py`
Expected: `3 passed`, `All checks passed!`, `2 files already formatted`.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/extract/engine_oracle.py tests/conformance/test_extract_engine_oracle.py tests/conformance/goldens/unit/engine
git commit -m "test(conformance): mlx-lm oracle and goldens for the native engine

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 2: Engine library skeleton: C ABI header, errors, JSON

**Model:** sonnet
**Chain:** engine
**Depends on:** 1

**Files:**
- Create: `native/engine/CMakeLists.txt`
- Create: `native/engine/include/omlx_engine.h`
- Create: `native/engine/src/error.h`, `native/engine/src/error.cpp`
- Create: `native/engine/src/json.h`, `native/engine/src/json.cpp`
- Create: `native/engine/tests/CMakeLists.txt`, `native/engine/tests/check.h`
- Test: `native/engine/tests/test_json.cpp`

**Interfaces:**
- Consumes: the goldens directory of Task 1 (only its path, through `OMLX_GOLDEN_DIR`).
- Produces:
  - `native/engine/include/omlx_engine.h`, final v0 ABI (`OMLX_ENGINE_ABI_VERSION 0u`). Tasks 5 and 6 implement every declared function; Task 7 mirrors every struct in Rust.
  - CMake target `omlx_engine` (static, PIC, links `mlx` PUBLIC, includes `include` PUBLIC and `src` PRIVATE), options `OMLX_ENGINE_BUILD_TESTS` (ON) and `OMLX_ENGINE_SANITIZE` (OFF); `install()` puts `lib/libomlx_engine.a` and `lib/mlx_library_dir.txt` (the directory of `libmlx`, no newline) under the install prefix. Later tasks only add source files to `add_library` and test names to `tests/CMakeLists.txt`.
  - `namespace omlx`: `class Error : std::runtime_error { Error(omlx_status, const std::string&); omlx_status code() const noexcept; }`; `const char* last_error() noexcept;` `void set_last_error(const char*) noexcept;` `template <typename F> omlx_status guard(F&& body) noexcept` (runs `body`, clears the thread-local message on success; maps `Error` to its code, `std::bad_alloc` to `OMLX_E_OOM` with message `"out of memory"`, other `std::exception` to `OMLX_E_INTERNAL`).
  - `namespace omlx::json`: `class Value` with `kind()`, `is_null()`, `as_bool()`, `as_number()`, `as_string()`, `as_array()` (each throws `Error(OMLX_E_INVALID)` on a kind mismatch) and `const Value* find(std::string_view key) const` (nullptr when absent or not an object); `Value parse(std::string_view)` (throws `Error(OMLX_E_INVALID, "json: <what> at byte <n>")`, nesting limit 64).
  - Test harness `tests/check.h`: `CHECK(cond)`, `CHECK_THROWS(expr, status)`, `golden_path(name)`, `read_jsonl(name)`, `tokens_of(value)`, `floats_of(value)`.

- [ ] **Step 1: Write the build files, the ABI header, the error guard and the failing JSON test**

Create `native/engine/CMakeLists.txt`:

```cmake
# SPDX-License-Identifier: Apache-2.0
cmake_minimum_required(VERSION 3.24)
project(omlx_engine LANGUAGES C CXX)

option(OMLX_ENGINE_BUILD_TESTS "Build the engine tests" ON)
option(OMLX_ENGINE_SANITIZE "Build with AddressSanitizer and UndefinedBehaviorSanitizer" OFF)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

find_package(MLX CONFIG REQUIRED)

if(OMLX_ENGINE_SANITIZE)
  add_compile_options(-fsanitize=address,undefined -fno-sanitize-recover=undefined
                      -fno-omit-frame-pointer)
  add_link_options(-fsanitize=address,undefined)
endif()

add_library(omlx_engine STATIC
  src/error.cpp
  src/json.cpp)
target_include_directories(omlx_engine PUBLIC include PRIVATE src)
target_link_libraries(omlx_engine PUBLIC mlx)
target_compile_options(omlx_engine PRIVATE -Wall -Wextra -Wpedantic -Werror)

get_target_property(OMLX_MLX_LIBRARY mlx LOCATION)
get_filename_component(OMLX_MLX_LIBRARY_DIR "${OMLX_MLX_LIBRARY}" DIRECTORY)
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/mlx_library_dir.txt" "${OMLX_MLX_LIBRARY_DIR}")

install(TARGETS omlx_engine ARCHIVE DESTINATION lib)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/mlx_library_dir.txt" DESTINATION lib)

if(OMLX_ENGINE_BUILD_TESTS)
  enable_testing()
  add_subdirectory(tests)
endif()
```

Create `native/engine/tests/CMakeLists.txt`:

```cmake
# SPDX-License-Identifier: Apache-2.0
set(OMLX_GOLDEN_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../tests/conformance/goldens/unit/engine"
    CACHE PATH "Directory that holds the engine goldens")

foreach(name test_json)
  add_executable(${name} ${name}.cpp)
  target_link_libraries(${name} PRIVATE omlx_engine)
  target_include_directories(${name} PRIVATE ../src)
  target_compile_definitions(${name} PRIVATE OMLX_GOLDEN_DIR="${OMLX_GOLDEN_DIR}")
  target_compile_options(${name} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  add_test(NAME ${name} COMMAND ${name})
endforeach()
```

Create `native/engine/include/omlx_engine.h` (the whole v0 ABI; the rules in its top comment bind Tasks 5 and 6):

```c
/* SPDX-License-Identifier: Apache-2.0 */
/*
 * C ABI between the Rust control plane and the C++ MLX engine.
 *
 * Rules that hold for every declaration in this file:
 *  - Handles are opaque. No C++ type crosses the boundary.
 *  - Every function returns omlx_status unless stated otherwise. No exception
 *    crosses. On failure, omlx_last_error() describes the cause.
 *  - Every struct starts with uint32_t struct_size. The caller sets it to
 *    sizeof(the struct) before the call; a smaller value is OMLX_E_INVALID.
 *  - The thread that calls omlx_engine_load() is the engine thread of that
 *    engine. Every function that takes an omlx_engine* or an omlx_seq* must
 *    run on it and returns OMLX_E_WRONG_THREAD otherwise. Runtime and payload
 *    functions may run on any thread.
 *  - The caller owns its inputs; the engine copies what it keeps.
 */
#ifndef OMLX_ENGINE_H
#define OMLX_ENGINE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define OMLX_ENGINE_ABI_VERSION 0u

typedef int32_t omlx_status;
enum {
  OMLX_OK = 0,
  OMLX_UNSUPPORTED = 1,
  OMLX_E_OOM = 2,
  OMLX_E_CACHE_CORRUPT = 3,
  OMLX_E_OVERFLOW = 4,
  OMLX_E_INVALID = 5,
  OMLX_E_WRONG_THREAD = 6,
  OMLX_E_INTERNAL = -1
};

enum {
  OMLX_FINISH_NONE = 0,
  OMLX_FINISH_STOP = 1,
  OMLX_FINISH_LENGTH = 2
};

enum {
  OMLX_DTYPE_FLOAT16 = 1,
  OMLX_DTYPE_BFLOAT16 = 2,
  OMLX_DTYPE_FLOAT32 = 3
};

#define OMLX_MAX_DIMS 8
#define OMLX_CACHE_END UINT32_MAX

typedef struct omlx_engine omlx_engine;
typedef struct omlx_seq omlx_seq;
typedef struct omlx_payload omlx_payload;

typedef struct omlx_rt_config {
  uint32_t struct_size;
  uint32_t reserved;
  uint64_t memory_limit_bytes; /* 0 keeps the current limit */
  uint64_t cache_limit_bytes;  /* 0 keeps the current limit */
} omlx_rt_config;

typedef struct omlx_memory_stats {
  uint32_t struct_size;
  uint32_t reserved;
  uint64_t active_bytes;
  uint64_t cache_bytes;
  uint64_t peak_bytes;
} omlx_memory_stats;

typedef struct omlx_load_params {
  uint32_t struct_size;
  uint32_t reserved;
  const char* model_dir; /* holds config.json and *.safetensors */
} omlx_load_params;

typedef struct omlx_engine_info {
  uint32_t struct_size;
  uint32_t vocab_size;
  uint32_t num_layers;
  uint32_t hidden_size;
  uint32_t num_kv_heads;
  uint32_t head_dim;
  uint32_t kv_dtype;           /* OMLX_DTYPE_* of cache tensors */
  uint32_t reserved;
  uint64_t kv_bytes_per_token; /* keys and values of all layers */
} omlx_engine_info;

typedef struct omlx_seq_params {
  uint32_t struct_size;
  uint32_t max_tokens;        /* > 0; the row finishes with LENGTH at this count */
  float temperature;          /* 0 selects argmax */
  uint32_t reserved;
  uint64_t seed;              /* starts the row's key chain when temperature > 0 */
  const uint32_t* stop_tokens; /* the row finishes with STOP on any of these */
  size_t n_stop_tokens;
} omlx_seq_params;

typedef struct omlx_prefill_result {
  uint32_t struct_size;
  uint32_t cache_tokens; /* tokens held by the sequence cache after the call */
} omlx_prefill_result;

typedef struct omlx_token_event {
  uint32_t struct_size;
  uint32_t token;
  uint64_t uid;
  uint32_t finish;       /* OMLX_FINISH_* */
  uint32_t cache_tokens; /* tokens held by the row's cache, this token included */
  const float* logprobs; /* vocab_size values; valid until the next omlx_decode_step */
} omlx_token_event;

typedef struct omlx_tensor_view {
  uint32_t struct_size;
  uint32_t dtype; /* OMLX_DTYPE_* */
  uint32_t ndim;
  uint32_t reserved;
  uint64_t shape[OMLX_MAX_DIMS];
  const void* data;
  size_t nbytes;
  const char* name; /* "layers.<i>.keys" or "layers.<i>.values" */
} omlx_tensor_view;

typedef struct omlx_cache_block {
  uint32_t struct_size;
  uint32_t reserved;
  const omlx_tensor_view* views;
  size_t n_views;
} omlx_cache_block;

/* Any thread. */
uint32_t omlx_abi_version(void);
/* Message of the last failed call on the calling thread; "" after a success. */
const char* omlx_last_error(void);
omlx_status omlx_rt_init(const omlx_rt_config* cfg);
omlx_status omlx_rt_memory(omlx_memory_stats* out);

/* The calling thread becomes the engine thread. */
omlx_status omlx_engine_load(const omlx_load_params* params, omlx_engine** out);
omlx_status omlx_engine_describe(const omlx_engine* engine, omlx_engine_info* out);
/* Fails with OMLX_E_INVALID while a sequence of the engine is alive. */
omlx_status omlx_engine_free(omlx_engine* engine);

omlx_status omlx_seq_new(omlx_engine* engine, const omlx_seq_params* params, omlx_seq** out);
/* Fails with OMLX_E_INVALID while the sequence is in the decode batch. */
omlx_status omlx_seq_free(omlx_seq* seq);

/* Runs tokens through the model and appends them to the sequence cache. */
omlx_status omlx_prefill(omlx_seq* seq, const uint32_t* tokens, size_t n_tokens,
                         omlx_prefill_result* out);

/*
 * Moves the sequence into the decode batch. last_token is run through the
 * model and the first output token is sampled; omlx_decode_step returns it.
 */
omlx_status omlx_batch_insert(omlx_engine* engine, omlx_seq* seq, uint32_t last_token,
                              uint64_t* uid_out);
/*
 * One decode step for every row: returns the token sampled by the previous
 * call for each row, runs it through the model and samples the next one.
 * A row whose event carries a finish reason has left the batch, with its
 * cache back in its sequence. cap smaller than the batch is OMLX_E_OVERFLOW
 * and leaves the batch untouched; *n_out is then the required capacity.
 */
omlx_status omlx_decode_step(omlx_engine* engine, omlx_token_event* out, size_t cap,
                             size_t* n_out);
/* Takes the row out of the batch; its cache goes back to its sequence. */
omlx_status omlx_batch_remove(omlx_engine* engine, uint64_t uid, omlx_seq** detached_out);

/*
 * Copies cache tokens [tok_begin, tok_end) of a detached sequence into host
 * memory. tok_end may be OMLX_CACHE_END. Two views per layer, keys first.
 */
omlx_status omlx_cache_extract(omlx_seq* seq, uint32_t tok_begin, uint32_t tok_end,
                               omlx_payload** out);
/* Any thread. The views stay valid until omlx_payload_release. */
omlx_status omlx_payload_views(const omlx_payload* payload, const omlx_tensor_view** views,
                               size_t* n_views);
/* Any thread. */
void omlx_payload_release(omlx_payload* payload);
/*
 * Fills the empty cache of a detached sequence from blocks that cover
 * consecutive token ranges. A block that does not fit the model is
 * OMLX_E_CACHE_CORRUPT and leaves the sequence empty.
 */
omlx_status omlx_cache_restore(omlx_seq* seq, const omlx_cache_block* blocks, size_t n_blocks);

#ifdef __cplusplus
}
#endif

#endif
```

Create `native/engine/src/error.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <new>
#include <stdexcept>
#include <string>

#include "omlx_engine.h"

namespace omlx {

class Error : public std::runtime_error {
 public:
  Error(omlx_status code, const std::string& message)
      : std::runtime_error(message), code_(code) {}
  omlx_status code() const noexcept { return code_; }

 private:
  omlx_status code_;
};

const char* last_error() noexcept;
void set_last_error(const char* message) noexcept;

template <typename F>
omlx_status guard(F&& body) noexcept {
  try {
    body();
    set_last_error("");
    return OMLX_OK;
  } catch (const Error& e) {
    set_last_error(e.what());
    return e.code();
  } catch (const std::bad_alloc&) {
    set_last_error("out of memory");
    return OMLX_E_OOM;
  } catch (const std::exception& e) {
    set_last_error(e.what());
    return OMLX_E_INTERNAL;
  } catch (...) {
    set_last_error("unknown failure");
    return OMLX_E_INTERNAL;
  }
}

}  // namespace omlx
```

Create `native/engine/src/error.cpp`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "error.h"

namespace omlx {

namespace {
thread_local std::string g_last_error;
}

const char* last_error() noexcept { return g_last_error.c_str(); }

void set_last_error(const char* message) noexcept {
  try {
    g_last_error = message;
  } catch (...) {
    g_last_error.clear();
  }
}

}  // namespace omlx
```

Create `native/engine/tests/check.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <string>
#include <vector>

#include "error.h"
#include "json.h"

#define CHECK(cond)                                                              \
  do {                                                                           \
    if (!(cond)) {                                                               \
      std::fprintf(stderr, "%s:%d: CHECK(%s) failed\n", __FILE__, __LINE__, #cond); \
      std::exit(1);                                                              \
    }                                                                            \
  } while (0)

#define CHECK_THROWS(expr, status)                                               \
  do {                                                                           \
    bool caught = false;                                                         \
    try {                                                                        \
      (void)(expr);                                                              \
    } catch (const omlx::Error& e) {                                             \
      caught = e.code() == (status);                                             \
    }                                                                            \
    if (!caught) {                                                               \
      std::fprintf(stderr, "%s:%d: %s did not throw %s\n", __FILE__, __LINE__, #expr, \
                   #status);                                                     \
      std::exit(1);                                                              \
    }                                                                            \
  } while (0)

inline std::string golden_path(const std::string& name) {
  return std::string(OMLX_GOLDEN_DIR) + "/" + name;
}

inline std::vector<omlx::json::Value> read_jsonl(const std::string& name) {
  std::ifstream in(golden_path(name));
  CHECK(in.good());
  std::vector<omlx::json::Value> out;
  std::string line;
  while (std::getline(in, line)) out.push_back(omlx::json::parse(line));
  CHECK(!out.empty());
  return out;
}

inline std::vector<uint32_t> tokens_of(const omlx::json::Value& v) {
  std::vector<uint32_t> out;
  for (const auto& item : v.as_array()) out.push_back(static_cast<uint32_t>(item.as_number()));
  return out;
}

inline std::vector<float> floats_of(const omlx::json::Value& v) {
  std::vector<float> out;
  for (const auto& item : v.as_array()) out.push_back(static_cast<float>(item.as_number()));
  return out;
}
```

Create `native/engine/tests/test_json.cpp`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <string>

#include "check.h"

using omlx::json::parse;
using omlx::json::Value;

static void parses_every_kind() {
  Value doc = parse(
      " {\"a\": 1, \"b\": [true, false, null], \"c\": {\"d\": \"x\\n\\u00e9\\ud83d\\ude00\\/\"},"
      " \"e\": -1.5e-3, \"f\": 1e-05} ");
  CHECK(doc.kind() == Value::Kind::Object);
  CHECK(doc.find("a")->as_number() == 1.0);
  const auto& b = doc.find("b")->as_array();
  CHECK(b.size() == 3);
  CHECK(b[0].as_bool() == true);
  CHECK(b[1].as_bool() == false);
  CHECK(b[2].is_null());
  CHECK(doc.find("c")->find("d")->as_string() == "x\n\xC3\xA9\xF0\x9F\x98\x80/");
  CHECK(doc.find("e")->as_number() == -0.0015);
  CHECK(doc.find("f")->as_number() == 1e-05);
  CHECK(doc.find("missing") == nullptr);
  CHECK(doc.find("a")->find("x") == nullptr);
}

static void rejects_malformed_documents() {
  const char* bad[] = {"",      "{",        "[1,]",          "{\"a\":1,}", "01",  "1.",
                       "1e",    "\"\\x\"",  "\"\\ud800\"",   "nul",        "1 2", "{\"a\" 1}",
                       "{1:2}", "\"abc",    "\"a\tb\"",      "-",          "[1 2]"};
  for (const char* text : bad) CHECK_THROWS(parse(text), OMLX_E_INVALID);
}

static void limits_nesting() {
  std::string ok = std::string(64, '[') + std::string(64, ']');
  CHECK(parse(ok).kind() == Value::Kind::Array);
  std::string deep = std::string(100000, '[');
  CHECK_THROWS(parse(deep), OMLX_E_INVALID);
}

static void typed_access_checks_the_kind() {
  Value doc = parse("{\"n\": 3, \"s\": \"x\"}");
  CHECK_THROWS(doc.find("n")->as_string(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_number(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_bool(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_array(), OMLX_E_INVALID);
}

int main() {
  parses_every_kind();
  rejects_malformed_documents();
  limits_nesting();
  typed_access_checks_the_kind();
  std::puts("test_json ok");
  return 0;
}
```

- [ ] **Step 2: Configure to verify it fails**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug`
Expected: `CMake Error at CMakeLists.txt:24 (add_library): Cannot find source file:` naming `src/json.cpp`.

- [ ] **Step 3: Implement the JSON reader**

Create `native/engine/src/json.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace omlx::json {

class Value {
 public:
  enum class Kind { Null, Bool, Number, String, Array, Object };

  Kind kind() const { return kind_; }
  bool is_null() const { return kind_ == Kind::Null; }

  /** Typed accessors throw Error(OMLX_E_INVALID) on a kind mismatch. */
  bool as_bool() const;
  double as_number() const;
  const std::string& as_string() const;
  const std::vector<Value>& as_array() const;

  /** Member of an object, or nullptr when absent or when this is not an object. */
  const Value* find(std::string_view key) const;

 private:
  friend class Parser;
  Kind kind_ = Kind::Null;
  bool bool_ = false;
  double number_ = 0.0;
  std::string string_;
  std::vector<Value> items_;
  std::vector<std::pair<std::string, Value>> members_;
};

/** Parses one JSON document. Throws Error(OMLX_E_INVALID) naming the byte offset. */
Value parse(std::string_view text);

}  // namespace omlx::json
```

Create `native/engine/src/json.cpp`. Numbers are converted with the classic locale so a host locale with a decimal comma cannot change a config value; surrogate pairs are combined and a lone surrogate is an error:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "json.h"

#include <locale>
#include <sstream>

#include "error.h"

namespace omlx::json {

namespace {
constexpr int kMaxDepth = 64;

[[noreturn]] void kind_error(const char* wanted) {
  throw Error(OMLX_E_INVALID, std::string("json: value is not ") + wanted);
}
}  // namespace

bool Value::as_bool() const {
  if (kind_ != Kind::Bool) kind_error("a boolean");
  return bool_;
}

double Value::as_number() const {
  if (kind_ != Kind::Number) kind_error("a number");
  return number_;
}

const std::string& Value::as_string() const {
  if (kind_ != Kind::String) kind_error("a string");
  return string_;
}

const std::vector<Value>& Value::as_array() const {
  if (kind_ != Kind::Array) kind_error("an array");
  return items_;
}

const Value* Value::find(std::string_view key) const {
  if (kind_ != Kind::Object) return nullptr;
  for (const auto& [name, value] : members_) {
    if (name == key) return &value;
  }
  return nullptr;
}

class Parser {
 public:
  explicit Parser(std::string_view text) : text_(text) {}

  Value document() {
    Value v = value(0);
    skip_space();
    if (pos_ != text_.size()) fail("trailing characters");
    return v;
  }

 private:
  [[noreturn]] void fail(const char* what) const {
    throw Error(OMLX_E_INVALID,
                std::string("json: ") + what + " at byte " + std::to_string(pos_));
  }

  void skip_space() {
    while (pos_ < text_.size()) {
      char c = text_[pos_];
      if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
      ++pos_;
    }
  }

  bool consume(char c) {
    if (pos_ < text_.size() && text_[pos_] == c) {
      ++pos_;
      return true;
    }
    return false;
  }

  void expect_word(std::string_view word) {
    if (text_.substr(pos_, word.size()) != word) fail("unexpected token");
    pos_ += word.size();
  }

  Value value(int depth) {
    if (depth > kMaxDepth) fail("nesting too deep");
    skip_space();
    if (pos_ >= text_.size()) fail("unexpected end");
    Value v;
    char c = text_[pos_];
    if (c == '{') {
      ++pos_;
      v.kind_ = Value::Kind::Object;
      skip_space();
      if (consume('}')) return v;
      while (true) {
        skip_space();
        if (pos_ >= text_.size() || text_[pos_] != '"') fail("expected a member name");
        std::string name = string();
        skip_space();
        if (!consume(':')) fail("expected ':'");
        v.members_.emplace_back(std::move(name), value(depth + 1));
        skip_space();
        if (consume(',')) continue;
        if (consume('}')) return v;
        fail("expected ',' or '}'");
      }
    }
    if (c == '[') {
      ++pos_;
      v.kind_ = Value::Kind::Array;
      skip_space();
      if (consume(']')) return v;
      while (true) {
        v.items_.push_back(value(depth + 1));
        skip_space();
        if (consume(',')) continue;
        if (consume(']')) return v;
        fail("expected ',' or ']'");
      }
    }
    if (c == '"') {
      v.kind_ = Value::Kind::String;
      v.string_ = string();
      return v;
    }
    if (c == 't') {
      expect_word("true");
      v.kind_ = Value::Kind::Bool;
      v.bool_ = true;
      return v;
    }
    if (c == 'f') {
      expect_word("false");
      v.kind_ = Value::Kind::Bool;
      return v;
    }
    if (c == 'n') {
      expect_word("null");
      return v;
    }
    v.kind_ = Value::Kind::Number;
    v.number_ = number();
    return v;
  }

  unsigned hex4() {
    if (pos_ + 4 > text_.size()) fail("truncated \\u escape");
    unsigned code = 0;
    for (int i = 0; i < 4; ++i) {
      char c = text_[pos_++];
      code <<= 4;
      if (c >= '0' && c <= '9') {
        code |= static_cast<unsigned>(c - '0');
      } else if (c >= 'a' && c <= 'f') {
        code |= static_cast<unsigned>(c - 'a' + 10);
      } else if (c >= 'A' && c <= 'F') {
        code |= static_cast<unsigned>(c - 'A' + 10);
      } else {
        fail("bad \\u escape");
      }
    }
    return code;
  }

  static void append_utf8(std::string& out, unsigned cp) {
    if (cp < 0x80) {
      out.push_back(static_cast<char>(cp));
    } else if (cp < 0x800) {
      out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp < 0x10000) {
      out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    }
  }

  std::string string() {
    ++pos_;
    std::string out;
    while (true) {
      if (pos_ >= text_.size()) fail("unterminated string");
      char c = text_[pos_++];
      if (c == '"') return out;
      if (static_cast<unsigned char>(c) < 0x20) fail("control character in string");
      if (c != '\\') {
        out.push_back(c);
        continue;
      }
      if (pos_ >= text_.size()) fail("unterminated escape");
      char e = text_[pos_++];
      switch (e) {
        case '"': out.push_back('"'); break;
        case '\\': out.push_back('\\'); break;
        case '/': out.push_back('/'); break;
        case 'b': out.push_back('\b'); break;
        case 'f': out.push_back('\f'); break;
        case 'n': out.push_back('\n'); break;
        case 'r': out.push_back('\r'); break;
        case 't': out.push_back('\t'); break;
        case 'u': {
          unsigned cp = hex4();
          if (cp >= 0xD800 && cp <= 0xDBFF) {
            if (!(consume('\\') && consume('u'))) fail("lone surrogate");
            unsigned low = hex4();
            if (low < 0xDC00 || low > 0xDFFF) fail("lone surrogate");
            cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
          } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
            fail("lone surrogate");
          }
          append_utf8(out, cp);
          break;
        }
        default: fail("bad escape");
      }
    }
  }

  bool digits() {
    size_t start = pos_;
    while (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') ++pos_;
    return pos_ > start;
  }

  double number() {
    size_t start = pos_;
    consume('-');
    if (consume('0')) {
      if (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') fail("leading zero");
    } else if (!digits()) {
      fail("unexpected token");
    }
    if (consume('.') && !digits()) fail("bad fraction");
    if (pos_ < text_.size() && (text_[pos_] == 'e' || text_[pos_] == 'E')) {
      ++pos_;
      if (!consume('+')) consume('-');
      if (!digits()) fail("bad exponent");
    }
    std::istringstream in(std::string(text_.substr(start, pos_ - start)));
    in.imbue(std::locale::classic());
    double out = 0.0;
    in >> out;
    if (in.fail()) fail("number out of range");
    return out;
  }

  std::string_view text_;
  size_t pos_ = 0;
};

Value parse(std::string_view text) { return Parser(text).document(); }

}  // namespace omlx::json
```

- [ ] **Step 4: Build and run the tests**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && rm -rf native/engine/build/dev && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`
Expected: the build finishes without warnings (they are errors) and `100% tests passed, 0 tests failed out of 1` (`test_json`).

- [ ] **Step 5: Commit**

```bash
git add native/engine/CMakeLists.txt native/engine/include native/engine/src native/engine/tests
git status --short native/engine   # expected: no build/ entries
git commit -m "feat(engine): omlx_engine.h v0, status guard and JSON reader

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 3: nn layers and KV caches

**Model:** opus
**Chain:** engine
**Depends on:** 2

**Files:**
- Create: `native/engine/src/nn.h`, `native/engine/src/nn.cpp`
- Create: `native/engine/src/kv_cache.h`, `native/engine/src/kv_cache.cpp`
- Modify: `native/engine/CMakeLists.txt` (two sources), `native/engine/tests/CMakeLists.txt` (one test name)
- Test: `native/engine/tests/test_kv_cache.cpp`

**Interfaces:**
- Consumes (Task 2): target `omlx_engine`; `tests/check.h` (`CHECK`).
- Produces (used by Tasks 4 and 5):
  - `namespace omlx::nn` (alias `mx = mlx::core`): `struct Linear { mx::array weight; std::optional<mx::array> bias; mx::array operator()(const mx::array&) const; }` (`x @ W^T (+ b)`); `struct Embedding { mx::array weight; mx::array operator()(const mx::array& ids) const; mx::array as_linear(const mx::array& x) const; }`; `struct RMSNorm { mx::array weight; float eps; ... }` (`mx::fast::rms_norm`); `struct RoPE { int dims; bool traditional; float base; float scale; mx::array operator()(const mx::array& x, int offset) const; mx::array operator()(const mx::array& x, const mx::array& offsets) const; }` (`mx::fast::rope`, the array form takes one offset per batch row); `mx::array silu(const mx::array&)`.
  - `namespace omlx`: `struct AttentionMask { std::string mode; std::optional<mx::array> values; }` (the `mask_mode`/`mask_arr` pair of `mx::fast::scaled_dot_product_attention`).
  - `class LayerCache` (abstract): `rope(const nn::RoPE&, const mx::array& x) const`, `update_and_fetch(keys, values) -> std::pair<mx::array, mx::array>`, `make_mask(int n) const -> AttentionMask`.
  - `class KVCache final : LayerCache` with public `std::optional<mx::array> keys, values; int offset = 0;` (shape `[1, H, offset, D]`; concatenates on update; mask `""` for one token, `"causal"` otherwise).
  - `class BatchKVCache final : LayerCache` with public `keys`, `values`, `std::vector<int> left_padding`, `std::vector<int> offset`, `int idx = 0`, `static constexpr int kStep = 256`, `static BatchKVCache from_single(const KVCache&)`, `void extend(const BatchKVCache&)`, `void filter(const std::vector<int>& keep)`, `KVCache extract(int row) const`. Layout and growth are mlx-lm's `BatchKVCache`: rows right-aligned at `idx`, storage grows in 256-token steps (trimmed to `idx` first when `idx` is not a multiple of 256), `extend` pads the shorter side on the left and trims or pads on the right to the larger storage, `filter` drops rows and then the padding every remaining row shares, the mask is `causal AND left_padding <= column`.

- [ ] **Step 1: Write the failing test**

Create `native/engine/tests/test_kv_cache.cpp`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <vector>

#include "check.h"
#include "kv_cache.h"

namespace mx = mlx::core;
using omlx::BatchKVCache;
using omlx::KVCache;

/** A cache of `len` tokens whose entries are base, base + 1, ... in storage order. */
static KVCache filled(int len, float base) {
  KVCache cache;
  auto values = mx::reshape(mx::arange(base, base + 2.0 * len * 2.0, 1.0, mx::float32),
                            {1, 2, len, 2});
  cache.update_and_fetch(values, mx::negative(values));
  return cache;
}

static std::vector<float> host(const mx::array& a) {
  mx::array flat = mx::reshape(mx::contiguous(a), {-1});
  mx::eval(flat);
  return std::vector<float>(flat.data<float>(), flat.data<float>() + flat.size());
}

static std::vector<bool> host_bool(const mx::array& a) {
  mx::array flat = mx::reshape(mx::astype(a, mx::uint8), {-1});
  mx::eval(flat);
  return std::vector<bool>(flat.data<uint8_t>(), flat.data<uint8_t>() + flat.size());
}

static void single_cache_appends_tokens() {
  KVCache cache = filled(3, 0.0f);
  CHECK(cache.offset == 3);
  CHECK(cache.make_mask(1).mode == "");
  CHECK(cache.make_mask(4).mode == "causal");
  auto extra = mx::full({1, 2, 2, 2}, 9.0f, mx::float32);
  auto [keys, values] = cache.update_and_fetch(extra, extra);
  CHECK(cache.offset == 5);
  CHECK(keys.shape() == mx::Shape({1, 2, 5, 2}));
  CHECK(host(keys) == std::vector<float>({0, 1, 2, 3, 4, 5, 9, 9, 9, 9,
                                          6, 7, 8, 9, 10, 11, 9, 9, 9, 9}));
}

static void batch_cache_grows_in_steps() {
  BatchKVCache batch = BatchKVCache::from_single(filled(3, 0.0f));
  CHECK(batch.idx == 3);
  CHECK(batch.offset == std::vector<int>({3}));
  CHECK(batch.left_padding == std::vector<int>({0}));
  auto one = mx::full({1, 2, 1, 2}, 7.0f, mx::float32);
  auto [keys, values] = batch.update_and_fetch(one, one);
  CHECK(batch.idx == 4);
  CHECK(batch.offset == std::vector<int>({4}));
  CHECK(batch.keys->shape(2) == 3 + BatchKVCache::kStep);
  CHECK(keys.shape() == mx::Shape({1, 2, 4, 2}));
  CHECK(host(keys) == std::vector<float>({0, 1, 2, 3, 4, 5, 7, 7, 6, 7, 8, 9, 10, 11, 7, 7}));
  CHECK(host(values) ==
        std::vector<float>({-0.0f, -1, -2, -3, -4, -5, 7, 7, -6, -7, -8, -9, -10, -11, 7, 7}));
}

static void empty_single_cache_becomes_an_empty_row() {
  BatchKVCache batch = BatchKVCache::from_single(KVCache{});
  CHECK(!batch.keys);
  CHECK(batch.idx == 0);
  CHECK(batch.offset == std::vector<int>({0}));
  auto one = mx::full({1, 2, 1, 2}, 7.0f, mx::float32);
  batch.update_and_fetch(one, one);
  CHECK(batch.idx == 1);
  CHECK(batch.keys->shape(2) == BatchKVCache::kStep);
}

static void extend_right_aligns_rows() {
  BatchKVCache batch = BatchKVCache::from_single(filled(5, 0.0f));
  batch.extend(BatchKVCache::from_single(filled(2, 100.0f)));
  CHECK(batch.idx == 5);
  CHECK(batch.left_padding == std::vector<int>({0, 3}));
  CHECK(batch.offset == std::vector<int>({5, 2}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 5, 2}));
  auto row1 = mx::slice(*batch.keys, {1, 0, 0, 0}, {2, 2, 5, 2});
  CHECK(host(row1) == std::vector<float>({0, 0, 0, 0, 0, 0, 100, 101, 102, 103,
                                          0, 0, 0, 0, 0, 0, 104, 105, 106, 107}));

  auto mask = batch.make_mask(1);
  CHECK(mask.mode == "array");
  CHECK(mask.values->shape() == mx::Shape({2, 1, 1, 6}));
  CHECK(host_bool(*mask.values) == std::vector<bool>({true, true, true, true, true, true,
                                                      false, false, false, true, true, true}));
}

static void extend_handles_an_empty_side() {
  BatchKVCache batch = BatchKVCache::from_single(KVCache{});
  batch.extend(BatchKVCache::from_single(filled(2, 0.0f)));
  CHECK(batch.idx == 2);
  CHECK(batch.left_padding == std::vector<int>({2, 0}));
  CHECK(batch.offset == std::vector<int>({0, 2}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 2, 2}));

  BatchKVCache both = BatchKVCache::from_single(KVCache{});
  both.extend(BatchKVCache::from_single(KVCache{}));
  CHECK(!both.keys);
  CHECK(both.left_padding == std::vector<int>({0, 0}));
  CHECK(both.offset == std::vector<int>({0, 0}));
}

static void filter_drops_rows_and_shared_padding() {
  BatchKVCache batch = BatchKVCache::from_single(filled(5, 0.0f));
  batch.extend(BatchKVCache::from_single(filled(2, 100.0f)));
  batch.extend(BatchKVCache::from_single(filled(4, 200.0f)));
  CHECK(batch.left_padding == std::vector<int>({0, 3, 1}));

  batch.filter({1, 2});
  CHECK(batch.idx == 4);
  CHECK(batch.left_padding == std::vector<int>({2, 0}));
  CHECK(batch.offset == std::vector<int>({2, 4}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 4, 2}));

  KVCache row = batch.extract(0);
  CHECK(row.offset == 2);
  CHECK(host(*row.keys) == std::vector<float>({100, 101, 102, 103, 104, 105, 106, 107}));
  CHECK(host(*row.values) ==
        std::vector<float>({-100, -101, -102, -103, -104, -105, -106, -107}));
  KVCache other = batch.extract(1);
  CHECK(other.offset == 4);
  CHECK(host(*other.keys)[0] == 200.0f);
}

int main() {
  single_cache_appends_tokens();
  batch_cache_grows_in_steps();
  empty_single_cache_becomes_an_empty_row();
  extend_right_aligns_rows();
  extend_handles_an_empty_side();
  filter_drops_rows_and_shared_padding();
  std::puts("test_kv_cache ok");
  return 0;
}
```

In `native/engine/tests/CMakeLists.txt`, change the test list line to:

```cmake
foreach(name test_json test_kv_cache)
```

- [ ] **Step 2: Build to verify it fails**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2`
Expected: FAIL, `test_kv_cache.cpp:5:10: fatal error: kv_cache.h: No such file or directory`.

- [ ] **Step 3: Implement the layers**

Create `native/engine/src/nn.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <optional>

#include "mlx/mlx.h"

namespace omlx::nn {

namespace mx = mlx::core;

struct Linear {
  mx::array weight;
  std::optional<mx::array> bias;
  mx::array operator()(const mx::array& x) const;
};

struct Embedding {
  mx::array weight;
  mx::array operator()(const mx::array& ids) const;
  mx::array as_linear(const mx::array& x) const;
};

struct RMSNorm {
  mx::array weight;
  float eps;
  mx::array operator()(const mx::array& x) const;
};

struct RoPE {
  int dims;
  bool traditional;
  float base;
  float scale;
  mx::array operator()(const mx::array& x, int offset) const;
  /** One offset per batch row. */
  mx::array operator()(const mx::array& x, const mx::array& offsets) const;
};

mx::array silu(const mx::array& x);

}  // namespace omlx::nn
```

Create `native/engine/src/nn.cpp`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "nn.h"

namespace omlx::nn {

mx::array Linear::operator()(const mx::array& x) const {
  if (bias) return mx::addmm(*bias, x, mx::transpose(weight));
  return mx::matmul(x, mx::transpose(weight));
}

mx::array Embedding::operator()(const mx::array& ids) const { return mx::take(weight, ids, 0); }

mx::array Embedding::as_linear(const mx::array& x) const {
  return mx::matmul(x, mx::transpose(weight));
}

mx::array RMSNorm::operator()(const mx::array& x) const {
  return mx::fast::rms_norm(x, weight, eps);
}

mx::array RoPE::operator()(const mx::array& x, int offset) const {
  return mx::fast::rope(x, dims, traditional, base, scale, offset);
}

mx::array RoPE::operator()(const mx::array& x, const mx::array& offsets) const {
  return mx::fast::rope(x, dims, traditional, base, scale, offsets);
}

mx::array silu(const mx::array& x) { return mx::multiply(x, mx::sigmoid(x)); }

}  // namespace omlx::nn
```

- [ ] **Step 4: Implement the caches**

Create `native/engine/src/kv_cache.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "mlx/mlx.h"
#include "nn.h"

namespace omlx {

namespace mx = mlx::core;

struct AttentionMask {
  std::string mode;
  std::optional<mx::array> values;
};

/** What one attention layer needs from its cache during a forward pass. */
class LayerCache {
 public:
  virtual ~LayerCache() = default;
  virtual mx::array rope(const nn::RoPE& rope, const mx::array& x) const = 0;
  virtual std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                           const mx::array& values) = 0;
  virtual AttentionMask make_mask(int n) const = 0;
};

/** Cache of one sequence for one layer: keys and values of shape [1, H, offset, D]. */
class KVCache final : public LayerCache {
 public:
  std::optional<mx::array> keys;
  std::optional<mx::array> values;
  int offset = 0;

  mx::array rope(const nn::RoPE& rope, const mx::array& x) const override;
  std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                   const mx::array& values) override;
  AttentionMask make_mask(int n) const override;
};

/**
 * Cache of the decode batch for one layer. Rows are right-aligned at idx;
 * row b holds idx - left_padding[b] tokens. Same layout and growth as
 * mlx-lm's BatchKVCache.
 */
class BatchKVCache final : public LayerCache {
 public:
  static constexpr int kStep = 256;

  std::optional<mx::array> keys;
  std::optional<mx::array> values;
  std::vector<int> left_padding;
  std::vector<int> offset;
  int idx = 0;

  static BatchKVCache from_single(const KVCache& cache);

  mx::array rope(const nn::RoPE& rope, const mx::array& x) const override;
  std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                   const mx::array& values) override;
  AttentionMask make_mask(int n) const override;

  void extend(const BatchKVCache& other);
  void filter(const std::vector<int>& keep);
  KVCache extract(int row) const;
};

}  // namespace omlx
```

Create `native/engine/src/kv_cache.cpp`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "kv_cache.h"

#include <algorithm>

namespace omlx {

namespace {

mx::array token_slice(const mx::array& a, int begin, int end) {
  return mx::slice(a, {0, 0, begin, 0}, {a.shape(0), a.shape(1), end, a.shape(3)});
}

mx::array int_vector(const std::vector<int>& v) {
  return mx::array(v.data(), {static_cast<int>(v.size())}, mx::int32);
}

}  // namespace

mx::array KVCache::rope(const nn::RoPE& rope, const mx::array& x) const {
  return rope(x, offset);
}

std::pair<mx::array, mx::array> KVCache::update_and_fetch(const mx::array& k,
                                                          const mx::array& v) {
  keys = keys ? mx::concatenate({*keys, k}, 2) : k;
  values = values ? mx::concatenate({*values, v}, 2) : v;
  offset += k.shape(2);
  return {*keys, *values};
}

AttentionMask KVCache::make_mask(int n) const {
  if (n == 1) return {"", std::nullopt};
  return {"causal", std::nullopt};
}

BatchKVCache BatchKVCache::from_single(const KVCache& cache) {
  BatchKVCache out;
  out.left_padding = {0};
  out.offset = {cache.offset};
  out.idx = cache.offset;
  if (cache.offset > 0) {
    out.keys = *cache.keys;
    out.values = *cache.values;
  }
  return out;
}

mx::array BatchKVCache::rope(const nn::RoPE& rope, const mx::array& x) const {
  return rope(x, int_vector(offset));
}

std::pair<mx::array, mx::array> BatchKVCache::update_and_fetch(const mx::array& k,
                                                               const mx::array& v) {
  int prev = idx;
  int n = k.shape(2);
  if (!keys || prev + n > keys->shape(2)) {
    int grow = ((kStep + n - 1) / kStep) * kStep;
    auto new_k = mx::zeros({k.shape(0), k.shape(1), grow, k.shape(3)}, k.dtype());
    auto new_v = mx::zeros({v.shape(0), v.shape(1), grow, v.shape(3)}, v.dtype());
    if (keys) {
      if (prev % kStep != 0) {
        keys = token_slice(*keys, 0, prev);
        values = token_slice(*values, 0, prev);
      }
      keys = mx::concatenate({*keys, new_k}, 2);
      values = mx::concatenate({*values, new_v}, 2);
    } else {
      keys = new_k;
      values = new_v;
    }
  }
  for (int& o : offset) o += n;
  idx += n;
  keys = mx::slice_update(*keys, k, mx::Shape{0, 0, prev, 0},
                          mx::Shape{keys->shape(0), keys->shape(1), idx, keys->shape(3)});
  values = mx::slice_update(*values, v, mx::Shape{0, 0, prev, 0},
                            mx::Shape{values->shape(0), values->shape(1), idx, values->shape(3)});
  return {token_slice(*keys, 0, idx), token_slice(*values, 0, idx)};
}

AttentionMask BatchKVCache::make_mask(int n) const {
  int batch = static_cast<int>(left_padding.size());
  auto rinds = mx::expand_dims(mx::arange(0, idx + n), 0);
  auto linds = mx::expand_dims(mx::arange(idx, idx + n), 1);
  auto causal = mx::greater_equal(linds, rinds);
  auto pad = mx::reshape(int_vector(left_padding), {batch, 1, 1, 1});
  return {"array", mx::logical_and(causal, mx::less_equal(pad, rinds))};
}

void BatchKVCache::extend(const BatchKVCache& other) {
  if (!keys && !other.keys) {
    left_padding.insert(left_padding.end(), other.left_padding.begin(),
                        other.left_padding.end());
    offset.insert(offset.end(), other.offset.begin(), other.offset.end());
    return;
  }
  const mx::array& ref = keys ? *keys : *other.keys;
  const mx::array& ref_v = values ? *values : *other.values;
  int max_idx = std::max(idx, other.idx);
  int max_size = std::max(keys ? keys->shape(2) : 0, other.keys ? other.keys->shape(2) : 0);

  auto padded = [&](const BatchKVCache& c, std::vector<int>& pad_out) {
    int rows = static_cast<int>(c.offset.size());
    auto k = c.keys ? *c.keys : mx::zeros({rows, ref.shape(1), 0, ref.shape(3)}, ref.dtype());
    auto v = c.values ? *c.values
                      : mx::zeros({rows, ref_v.shape(1), 0, ref_v.shape(3)}, ref_v.dtype());
    int left = max_idx - c.idx;
    int right = max_size - k.shape(2) - left;
    if (right < 0) {
      k = token_slice(k, 0, k.shape(2) + right);
      v = token_slice(v, 0, v.shape(2) + right);
      right = 0;
    }
    if (left != 0 || right != 0) {
      std::vector<std::pair<int, int>> width = {{0, 0}, {0, 0}, {left, right}, {0, 0}};
      k = mx::pad(k, width, mx::array(0, k.dtype()));
      v = mx::pad(v, width, mx::array(0, v.dtype()));
    }
    for (int p : c.left_padding) pad_out.push_back(p + left);
    return std::make_pair(k, v);
  };

  std::vector<int> new_padding;
  auto [ka, va] = padded(*this, new_padding);
  auto [kb, vb] = padded(other, new_padding);
  keys = mx::concatenate({ka, kb}, 0);
  values = mx::concatenate({va, vb}, 0);
  left_padding = std::move(new_padding);
  offset.insert(offset.end(), other.offset.begin(), other.offset.end());
  idx = max_idx;
}

void BatchKVCache::filter(const std::vector<int>& keep) {
  if (keys) {
    auto rows = int_vector(keep);
    keys = mx::take(*keys, rows, 0);
    values = mx::take(*values, rows, 0);
  }
  std::vector<int> new_offset;
  std::vector<int> new_padding;
  for (int r : keep) {
    new_offset.push_back(offset[r]);
    new_padding.push_back(left_padding[r]);
  }
  offset = std::move(new_offset);
  left_padding = std::move(new_padding);

  int min_pad = *std::min_element(left_padding.begin(), left_padding.end());
  if (min_pad > 0) {
    if (keys) {
      keys = token_slice(*keys, min_pad, keys->shape(2));
      values = token_slice(*values, min_pad, values->shape(2));
    }
    idx -= min_pad;
    for (int& p : left_padding) p -= min_pad;
  }
}

KVCache BatchKVCache::extract(int row) const {
  KVCache out;
  int pad = left_padding[row];
  out.offset = idx - pad;
  if (out.offset > 0) {
    auto take_row = [&](const mx::array& a) {
      return mx::contiguous(
          mx::slice(a, {row, 0, pad, 0}, {row + 1, a.shape(1), idx, a.shape(3)}));
    };
    out.keys = take_row(*keys);
    out.values = take_row(*values);
  }
  return out;
}

}  // namespace omlx
```

In `native/engine/CMakeLists.txt`, the library sources become:

```cmake
add_library(omlx_engine STATIC
  src/error.cpp
  src/json.cpp
  src/kv_cache.cpp
  src/nn.cpp)
```

- [ ] **Step 5: Build and run the tests**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`
Expected: `100% tests passed, 0 tests failed out of 2`.

- [ ] **Step 6: Commit**

```bash
git add native/engine/CMakeLists.txt native/engine/src native/engine/tests
git commit -m "feat(engine): nn layers and single and batch KV caches

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 4: Llama decoder

**Model:** opus
**Chain:** engine
**Depends on:** 3

**Files:**
- Create: `native/engine/src/llama.h`, `native/engine/src/llama.cpp`
- Modify: `native/engine/CMakeLists.txt` (one source), `native/engine/tests/CMakeLists.txt` (one test name)
- Test: `native/engine/tests/test_llama.cpp`

**Interfaces:**
- Consumes: Task 2 `omlx::Error`, `omlx::json::{Value, parse}`, `tests/check.h` (`CHECK`, `CHECK_THROWS`, `golden_path`, `read_jsonl`, `tokens_of`, `floats_of`); Task 3 `omlx::nn::{Linear, Embedding, RMSNorm, RoPE, silu}`, `omlx::{LayerCache, KVCache, AttentionMask}`; Task 1 goldens `model/`, `model_untied/`, `logits.jsonl`.
- Produces (used by Task 5):
  - `struct omlx::LlamaConfig` with `hidden_size, num_hidden_layers, intermediate_size, num_attention_heads, num_key_value_heads, head_dim, vocab_size` (int), `rms_norm_eps, rope_theta (10000), rope_scale (1)` (float), `rope_traditional (false), tie_word_embeddings (true), attention_bias (false), mlp_bias (false)` (bool) and `static LlamaConfig from_json(const json::Value&)`. Defaults follow `mlx_lm.models.llama.ModelArgs`: `num_key_value_heads = num_attention_heads`, `head_dim = hidden_size / num_attention_heads`. `OMLX_E_INVALID` for a missing or malformed field (message `config.json: missing <key>` / `config.json: bad value for <key>`); `OMLX_UNSUPPORTED` for `model_type` other than `llama` (message `model_type <t> is not supported`), a `quantization` entry, a `layer_types` entry other than `full_attention`, or a `rope_scaling` type other than `default`/`linear`.
  - `class omlx::LlamaModel`: `static LlamaModel load(const std::string& model_dir)` (reads `config.json` and every `model*.safetensors` in sorted order, drops `self_attn.rotary_emb.inv_freq`, ignores `lm_head.weight` when tied, rejects a missing, misshaped or unexpected weight with `OMLX_E_INVALID`, and non-float weights with `OMLX_UNSUPPORTED`); `const LlamaConfig& config() const`; `mx::Dtype dtype() const` (the embedding dtype, which the KV cache inherits); `mx::array forward(const mx::array& tokens, const std::vector<LayerCache*>& caches) const` (tokens `[B, L]` int32 or uint32, one cache per layer, returns logits `[B, L, vocab]`; the mask comes from the first layer's cache).

- [ ] **Step 1: Write the failing test**

Create `native/engine/tests/test_llama.cpp`. `logits_match_mlx_lm` compares 18 logit rows (2 prefill rows and 2 x 8 cached decode steps, both models) within 1e-4; `sharded_weights_load_like_one_file` covers Review Focus item 2:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <cmath>
#include <filesystem>
#include <fstream>
#include <string>
#include <unordered_map>

#include "check.h"
#include "llama.h"

namespace mx = mlx::core;
using omlx::KVCache;
using omlx::LayerCache;
using omlx::LlamaConfig;
using omlx::LlamaModel;

static const char* kBase =
    "\"hidden_size\": 32, \"num_hidden_layers\": 2, \"intermediate_size\": 64,"
    " \"num_attention_heads\": 4, \"rms_norm_eps\": 1e-05, \"vocab_size\": 64";

static LlamaConfig config_of(const std::string& extra) {
  return LlamaConfig::from_json(omlx::json::parse("{" + std::string(kBase) + extra + "}"));
}

static void config_defaults_match_mlx_lm() {
  LlamaConfig c = config_of(", \"model_type\": \"llama\"");
  CHECK(c.num_key_value_heads == 4);
  CHECK(c.head_dim == 8);
  CHECK(c.rope_theta == 10000.0f);
  CHECK(c.rope_scale == 1.0f);
  CHECK(!c.rope_traditional);
  CHECK(c.tie_word_embeddings);
  CHECK(!c.attention_bias);
  CHECK(!c.mlp_bias);
}

static void config_reads_optional_fields() {
  LlamaConfig c = config_of(
      ", \"model_type\": \"llama\", \"num_key_value_heads\": 2, \"head_dim\": 6,"
      " \"rope_theta\": 500.0, \"rope_traditional\": true, \"tie_word_embeddings\": false,"
      " \"attention_bias\": true, \"mlp_bias\": true,"
      " \"rope_scaling\": {\"type\": \"linear\", \"factor\": 4.0},"
      " \"layer_types\": [\"full_attention\", \"full_attention\"]");
  CHECK(c.num_key_value_heads == 2);
  CHECK(c.head_dim == 6);
  CHECK(c.rope_theta == 500.0f);
  CHECK(c.rope_scale == 0.25f);
  CHECK(c.rope_traditional);
  CHECK(!c.tie_word_embeddings);
  CHECK(c.attention_bias);
  CHECK(c.mlp_bias);
}

static void config_rejects_what_the_decoder_cannot_run() {
  CHECK_THROWS(config_of(""), OMLX_E_INVALID);
  CHECK_THROWS(config_of(", \"model_type\": \"qwen3\""), OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"quantization\": {\"bits\": 4}"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\","
                         " \"layer_types\": [\"full_attention\", \"sliding_attention\"]"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"rope_scaling\": {\"type\": \"yarn\"}"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"num_key_value_heads\": 3"),
               OMLX_E_INVALID);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"head_dim\": 7"), OMLX_E_INVALID);
  CHECK_THROWS(LlamaConfig::from_json(omlx::json::parse(
                   "{\"model_type\": \"llama\", \"hidden_size\": 0}")),
               OMLX_E_INVALID);
}

static void load_rejects_a_directory_without_a_model() {
  CHECK_THROWS(LlamaModel::load(golden_path("does-not-exist")), OMLX_E_INVALID);
  CHECK_THROWS(LlamaModel::load(std::string(OMLX_GOLDEN_DIR)), OMLX_E_INVALID);
}

static std::vector<LayerCache*> pointers(std::vector<KVCache>& caches) {
  std::vector<LayerCache*> out;
  for (KVCache& c : caches) out.push_back(&c);
  return out;
}

static mx::array token_row(const std::vector<uint32_t>& tokens) {
  return mx::array(tokens.data(), {1, static_cast<int>(tokens.size())}, mx::uint32);
}

static double max_abs_diff(const mx::array& last_logits, const std::vector<float>& want) {
  mx::array flat = mx::reshape(last_logits, {-1});
  mx::eval(flat);
  CHECK(flat.size() == want.size());
  const float* got = flat.data<float>();
  double worst = 0.0;
  for (size_t i = 0; i < want.size(); ++i) {
    worst = std::max(worst, std::fabs(static_cast<double>(got[i]) - want[i]));
  }
  return worst;
}

static mx::array last_position(const mx::array& logits) {
  int len = logits.shape(1);
  return mx::slice(logits, {0, len - 1, 0}, {1, len, logits.shape(2)});
}

static void logits_match_mlx_lm() {
  size_t checked = 0;
  for (const auto& record : read_jsonl("logits.jsonl")) {
    LlamaModel model = LlamaModel::load(golden_path(record.find("model")->as_string()));
    std::vector<KVCache> caches(static_cast<size_t>(model.config().num_hidden_layers));
    if (record.find("case")->as_string() == "prefill") {
      auto logits = model.forward(token_row(tokens_of(*record.find("tokens"))), pointers(caches));
      CHECK(max_abs_diff(last_position(logits), floats_of(*record.find("logits"))) < 1e-4);
      CHECK(caches[0].offset == 12);
      ++checked;
      continue;
    }
    mx::eval(model.forward(token_row(tokens_of(*record.find("prefill"))), pointers(caches)));
    for (const auto& step : record.find("steps")->as_array()) {
      uint32_t token = static_cast<uint32_t>(step.find("token")->as_number());
      auto logits = model.forward(token_row({token}), pointers(caches));
      CHECK(max_abs_diff(logits, floats_of(*step.find("logits"))) < 1e-4);
      ++checked;
    }
  }
  CHECK(checked == 18);
}

static void sharded_weights_load_like_one_file() {
  namespace fs = std::filesystem;
  fs::path dir = fs::temp_directory_path() / "omlx-engine-sharded";
  fs::remove_all(dir);
  fs::create_directories(dir);
  fs::copy_file(golden_path("model/config.json"), dir / "config.json");
  std::ofstream(dir / "model.safetensors.index.json") << "{}";
  std::unordered_map<std::string, mx::array> first;
  std::unordered_map<std::string, mx::array> second;
  for (auto& [name, value] : mx::load_safetensors(golden_path("model/model.safetensors")).first) {
    (name.starts_with("model.layers.1.") ? second : first).insert_or_assign(name, value);
  }
  CHECK(first.size() == 11 && second.size() == 9);
  mx::save_safetensors((dir / "model-00001-of-00002.safetensors").string(), first);
  mx::save_safetensors((dir / "model-00002-of-00002.safetensors").string(), second);

  LlamaModel whole = LlamaModel::load(golden_path("model"));
  LlamaModel sharded = LlamaModel::load(dir.string());
  std::vector<uint32_t> prompt = {3, 17, 42, 9};
  std::vector<KVCache> a(2);
  std::vector<KVCache> b(2);
  auto want = whole.forward(token_row(prompt), pointers(a));
  auto got = sharded.forward(token_row(prompt), pointers(b));
  mx::eval({want, got});
  CHECK(mx::array_equal(want, got).item<bool>());
  fs::remove_all(dir);
}

int main() {
  config_defaults_match_mlx_lm();
  config_reads_optional_fields();
  config_rejects_what_the_decoder_cannot_run();
  load_rejects_a_directory_without_a_model();
  logits_match_mlx_lm();
  sharded_weights_load_like_one_file();
  std::puts("test_llama ok");
  return 0;
}
```

In `native/engine/tests/CMakeLists.txt`, change the test list line to:

```cmake
foreach(name test_json test_kv_cache test_llama)
```

- [ ] **Step 2: Build to verify it fails**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2`
Expected: FAIL, `test_llama.cpp:9:10: fatal error: llama.h: No such file or directory`.

- [ ] **Step 3: Implement the decoder**

Create `native/engine/src/llama.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <string>
#include <vector>

#include "json.h"
#include "kv_cache.h"
#include "nn.h"

namespace omlx {

struct LlamaConfig {
  int hidden_size = 0;
  int num_hidden_layers = 0;
  int intermediate_size = 0;
  int num_attention_heads = 0;
  int num_key_value_heads = 0;
  int head_dim = 0;
  int vocab_size = 0;
  float rms_norm_eps = 0.0f;
  float rope_theta = 10000.0f;
  float rope_scale = 1.0f;
  bool rope_traditional = false;
  bool tie_word_embeddings = true;
  bool attention_bias = false;
  bool mlp_bias = false;

  /**
   * Reads a config.json document. Throws Error(OMLX_E_INVALID) for a missing
   * or malformed field and Error(OMLX_UNSUPPORTED) for a model this decoder
   * does not implement.
   */
  static LlamaConfig from_json(const json::Value& doc);
};

class LlamaModel {
 public:
  /** Loads config.json and model*.safetensors from a model directory. */
  static LlamaModel load(const std::string& model_dir);

  const LlamaConfig& config() const { return config_; }
  mx::Dtype dtype() const { return embed_.weight.dtype(); }

  /** Logits of shape [B, L, vocab] for int32 tokens [B, L]; one cache per layer. */
  mx::array forward(const mx::array& tokens, const std::vector<LayerCache*>& caches) const;

 private:
  struct Block {
    nn::Linear q_proj, k_proj, v_proj, o_proj;
    nn::Linear gate_proj, down_proj, up_proj;
    nn::RMSNorm input_norm, post_attention_norm;
  };

  LlamaModel(LlamaConfig config, nn::Embedding embed, std::vector<Block> blocks,
             nn::RMSNorm norm, std::optional<nn::Linear> lm_head);

  mx::array attention(const Block& block, const mx::array& x, const AttentionMask& mask,
                      LayerCache& cache) const;

  LlamaConfig config_;
  nn::Embedding embed_;
  std::vector<Block> blocks_;
  nn::RMSNorm norm_;
  std::optional<nn::Linear> lm_head_;
  nn::RoPE rope_;
  float scale_;
};

}  // namespace omlx
```

Create `native/engine/src/llama.cpp`. The block is pre-norm attention plus SwiGLU MLP; RoPE is applied through the cache (`cache.rope`) so a batch cache can rotate each row at its own offset; attention is `mx::fast::scaled_dot_product_attention` with scale `1/sqrt(head_dim)` and the cache's mask:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "llama.h"

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <sstream>
#include <unordered_map>

#include "error.h"

namespace omlx {

namespace {

using WeightMap = std::unordered_map<std::string, mx::array>;

int required_int(const json::Value& doc, const char* key) {
  const json::Value* v = doc.find(key);
  if (!v) throw Error(OMLX_E_INVALID, std::string("config.json: missing ") + key);
  double n = v->as_number();
  if (n < 1.0 || n > 1e9 || n != std::floor(n)) {
    throw Error(OMLX_E_INVALID, std::string("config.json: bad value for ") + key);
  }
  return static_cast<int>(n);
}

int optional_int(const json::Value& doc, const char* key, int fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return required_int(doc, key);
}

bool optional_bool(const json::Value& doc, const char* key, bool fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return v->as_bool();
}

float optional_float(const json::Value& doc, const char* key, float fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return static_cast<float>(v->as_number());
}

std::string read_file(const std::filesystem::path& path) {
  std::ifstream in(path, std::ios::binary);
  if (!in) throw Error(OMLX_E_INVALID, "cannot read " + path.string());
  std::ostringstream out;
  out << in.rdbuf();
  return out.str();
}

mx::array take_weight(WeightMap& weights, const std::string& name, const mx::Shape& shape) {
  auto it = weights.find(name);
  if (it == weights.end()) throw Error(OMLX_E_INVALID, "missing weight " + name);
  if (it->second.shape() != shape) {
    throw Error(OMLX_E_INVALID, "weight " + name + " has an unexpected shape");
  }
  mx::array out = it->second;
  weights.erase(it);
  return out;
}

nn::Linear take_linear(WeightMap& weights, const std::string& prefix, int out_dims,
                       int in_dims, bool bias) {
  nn::Linear layer{take_weight(weights, prefix + ".weight", {out_dims, in_dims}), std::nullopt};
  if (bias) layer.bias = take_weight(weights, prefix + ".bias", {out_dims});
  return layer;
}

}  // namespace

LlamaConfig LlamaConfig::from_json(const json::Value& doc) {
  const json::Value* type = doc.find("model_type");
  if (!type) throw Error(OMLX_E_INVALID, "config.json: missing model_type");
  if (type->as_string() != "llama") {
    throw Error(OMLX_UNSUPPORTED, "model_type " + type->as_string() + " is not supported");
  }
  if (doc.find("quantization")) {
    throw Error(OMLX_UNSUPPORTED, "quantized weights are not supported");
  }

  LlamaConfig c;
  c.hidden_size = required_int(doc, "hidden_size");
  c.num_hidden_layers = required_int(doc, "num_hidden_layers");
  c.intermediate_size = required_int(doc, "intermediate_size");
  c.num_attention_heads = required_int(doc, "num_attention_heads");
  c.vocab_size = required_int(doc, "vocab_size");
  const json::Value* eps = doc.find("rms_norm_eps");
  if (!eps) throw Error(OMLX_E_INVALID, "config.json: missing rms_norm_eps");
  c.rms_norm_eps = static_cast<float>(eps->as_number());
  c.num_key_value_heads = optional_int(doc, "num_key_value_heads", c.num_attention_heads);
  c.head_dim = optional_int(doc, "head_dim", c.hidden_size / c.num_attention_heads);
  c.rope_theta = optional_float(doc, "rope_theta", 10000.0f);
  c.rope_traditional = optional_bool(doc, "rope_traditional", false);
  c.tie_word_embeddings = optional_bool(doc, "tie_word_embeddings", true);
  c.attention_bias = optional_bool(doc, "attention_bias", false);
  c.mlp_bias = optional_bool(doc, "mlp_bias", false);

  if (c.num_attention_heads % c.num_key_value_heads != 0) {
    throw Error(OMLX_E_INVALID,
                "config.json: num_attention_heads is not a multiple of num_key_value_heads");
  }
  if (c.head_dim % 2 != 0) throw Error(OMLX_E_INVALID, "config.json: head_dim must be even");

  if (const json::Value* types = doc.find("layer_types"); types && !types->is_null()) {
    for (const json::Value& t : types->as_array()) {
      if (t.as_string() != "full_attention") {
        throw Error(OMLX_UNSUPPORTED, "layer type " + t.as_string() + " is not supported");
      }
    }
  }
  if (const json::Value* scaling = doc.find("rope_scaling"); scaling && !scaling->is_null()) {
    const json::Value* kind = scaling->find("type");
    if (!kind || kind->is_null()) kind = scaling->find("rope_type");
    std::string name = kind && !kind->is_null() ? kind->as_string() : "default";
    if (name == "linear") {
      const json::Value* factor = scaling->find("factor");
      if (!factor) throw Error(OMLX_E_INVALID, "config.json: rope_scaling has no factor");
      c.rope_scale = static_cast<float>(1.0 / factor->as_number());
    } else if (name != "default") {
      throw Error(OMLX_UNSUPPORTED, "rope_scaling type " + name + " is not supported");
    }
  }
  return c;
}

LlamaModel::LlamaModel(LlamaConfig config, nn::Embedding embed, std::vector<Block> blocks,
                       nn::RMSNorm norm, std::optional<nn::Linear> lm_head)
    : config_(config),
      embed_(std::move(embed)),
      blocks_(std::move(blocks)),
      norm_(std::move(norm)),
      lm_head_(std::move(lm_head)),
      rope_{config.head_dim, config.rope_traditional, config.rope_theta, config.rope_scale},
      scale_(1.0f / std::sqrt(static_cast<float>(config.head_dim))) {}

LlamaModel LlamaModel::load(const std::string& model_dir) {
  namespace fs = std::filesystem;
  fs::path dir(model_dir);
  const LlamaConfig c = LlamaConfig::from_json(json::parse(read_file(dir / "config.json")));

  std::vector<fs::path> files;
  for (const auto& entry : fs::directory_iterator(dir)) {
    std::string name = entry.path().filename().string();
    if (name.starts_with("model") && name.ends_with(".safetensors")) {
      files.push_back(entry.path());
    }
  }
  if (files.empty()) throw Error(OMLX_E_INVALID, "no model*.safetensors in " + model_dir);
  std::sort(files.begin(), files.end());

  WeightMap weights;
  std::vector<mx::array> loaded;
  for (const fs::path& file : files) {
    for (auto& [name, value] : mx::load_safetensors(file.string()).first) {
      if (name.find("self_attn.rotary_emb.inv_freq") != std::string::npos) continue;
      weights.insert_or_assign(name, value);
      loaded.push_back(value);
    }
  }
  mx::eval(loaded);
  if (c.tie_word_embeddings) weights.erase("lm_head.weight");

  const int h = c.hidden_size;
  const int q_dims = c.num_attention_heads * c.head_dim;
  const int kv_dims = c.num_key_value_heads * c.head_dim;
  nn::Embedding embed{take_weight(weights, "model.embed_tokens.weight", {c.vocab_size, h})};
  std::vector<Block> blocks;
  for (int i = 0; i < c.num_hidden_layers; ++i) {
    std::string p = "model.layers." + std::to_string(i);
    blocks.push_back(Block{
        take_linear(weights, p + ".self_attn.q_proj", q_dims, h, c.attention_bias),
        take_linear(weights, p + ".self_attn.k_proj", kv_dims, h, c.attention_bias),
        take_linear(weights, p + ".self_attn.v_proj", kv_dims, h, c.attention_bias),
        take_linear(weights, p + ".self_attn.o_proj", h, q_dims, c.attention_bias),
        take_linear(weights, p + ".mlp.gate_proj", c.intermediate_size, h, c.mlp_bias),
        take_linear(weights, p + ".mlp.down_proj", h, c.intermediate_size, c.mlp_bias),
        take_linear(weights, p + ".mlp.up_proj", c.intermediate_size, h, c.mlp_bias),
        nn::RMSNorm{take_weight(weights, p + ".input_layernorm.weight", {h}), c.rms_norm_eps},
        nn::RMSNorm{take_weight(weights, p + ".post_attention_layernorm.weight", {h}),
                    c.rms_norm_eps},
    });
  }
  nn::RMSNorm norm{take_weight(weights, "model.norm.weight", {h}), c.rms_norm_eps};
  std::optional<nn::Linear> lm_head;
  if (!c.tie_word_embeddings) lm_head = take_linear(weights, "lm_head", c.vocab_size, h, false);
  if (!weights.empty()) {
    throw Error(OMLX_E_INVALID, "unexpected weight " + weights.begin()->first);
  }

  mx::Dtype dtype = embed.weight.dtype();
  if (dtype != mx::float32 && dtype != mx::float16 && dtype != mx::bfloat16) {
    throw Error(OMLX_UNSUPPORTED, "weights must be float32, float16 or bfloat16");
  }
  return LlamaModel(c, std::move(embed), std::move(blocks), std::move(norm), std::move(lm_head));
}

mx::array LlamaModel::attention(const Block& block, const mx::array& x,
                                const AttentionMask& mask, LayerCache& cache) const {
  const int batch = x.shape(0);
  const int len = x.shape(1);
  auto split_heads = [&](const mx::array& a, int heads) {
    return mx::transpose(mx::reshape(a, {batch, len, heads, -1}), {0, 2, 1, 3});
  };
  auto queries = split_heads(block.q_proj(x), config_.num_attention_heads);
  auto keys = split_heads(block.k_proj(x), config_.num_key_value_heads);
  auto values = split_heads(block.v_proj(x), config_.num_key_value_heads);

  queries = cache.rope(rope_, queries);
  keys = cache.rope(rope_, keys);
  auto [all_keys, all_values] = cache.update_and_fetch(keys, values);

  auto out = mx::fast::scaled_dot_product_attention(queries, all_keys, all_values, scale_, -1,
                                                    mask.mode, mask.values);
  out = mx::reshape(mx::transpose(out, {0, 2, 1, 3}), {batch, len, -1});
  return block.o_proj(out);
}

mx::array LlamaModel::forward(const mx::array& tokens,
                              const std::vector<LayerCache*>& caches) const {
  auto h = embed_(tokens);
  AttentionMask mask = caches.front()->make_mask(tokens.shape(1));
  for (size_t i = 0; i < blocks_.size(); ++i) {
    const Block& b = blocks_[i];
    h = mx::add(h, attention(b, b.input_norm(h), mask, *caches[i]));
    auto n = b.post_attention_norm(h);
    h = mx::add(h, b.down_proj(mx::multiply(nn::silu(b.gate_proj(n)), b.up_proj(n))));
  }
  h = norm_(h);
  return lm_head_ ? (*lm_head_)(h) : embed_.as_linear(h);
}

}  // namespace omlx
```

In `native/engine/CMakeLists.txt`, the library sources become:

```cmake
add_library(omlx_engine STATIC
  src/error.cpp
  src/json.cpp
  src/kv_cache.cpp
  src/llama.cpp
  src/nn.cpp)
```

- [ ] **Step 4: Build and run the tests**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`
Expected: `100% tests passed, 0 tests failed out of 3`.

- [ ] **Step 5: Commit**

```bash
git add native/engine/CMakeLists.txt native/engine/src native/engine/tests
git commit -m "feat(engine): llama decoder loaded from config.json and safetensors

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 5: Decode batch and the C ABI core

**Model:** opus
**Chain:** engine
**Depends on:** 4

**Files:**
- Create: `native/engine/src/batch.h`, `native/engine/src/batch.cpp`
- Create: `native/engine/src/engine.cpp`
- Modify: `native/engine/CMakeLists.txt` (two sources), `native/engine/tests/CMakeLists.txt` (the C11 check and one test name)
- Test: `native/engine/tests/abi_c11.c`, `native/engine/tests/test_engine_parity.cpp`

**Interfaces:**
- Consumes: Task 2 `omlx_engine.h` (every declaration), `omlx::Error`, `omlx::guard`, `omlx::last_error`; Task 3 `omlx::KVCache`, `omlx::BatchKVCache` (`from_single`, `extend`, `filter`, `extract`, public `offset`), `omlx::LayerCache`; Task 4 `omlx::LlamaModel` (`load`, `config`, `dtype`, `forward`), `omlx::LlamaConfig`; Task 1 goldens `greedy.jsonl`, `sampled.jsonl`, `batch.jsonl`.
- Produces:
  - `struct omlx::SeqState { uint32_t max_tokens; float temperature; std::vector<uint32_t> stop_tokens; std::optional<mx::array> key; std::vector<KVCache> cache; uint32_t generated; }`.
  - `class omlx::DecodeBatch` with `explicit DecodeBatch(const LlamaModel&)`, `size()`, `void insert(uint64_t uid, SeqState*, uint32_t last_token)`, `void step(std::vector<StepEvent>&)`, `void remove(uint64_t uid)`; `struct omlx::StepEvent { uint64_t uid; uint32_t token; uint32_t finish; uint32_t cache_tokens; const float* logprobs; }`. Semantics of mlx-lm's `GenerationBatch`: `insert` runs `last_token` through the model on the row's own cache, samples the row's first token and appends the row; `step` returns, for each row, the token sampled by the previous call, feeds it to the model for the whole batch at once and samples the next tokens (asynchronously evaluated), then finishes rows with `LENGTH` when `generated >= max_tokens` and with `STOP` when the token is a stop token (STOP wins when both hold); finished and removed rows get their cache back through `BatchKVCache::extract`. Greedy rows use argmax; a row with `temperature > 0` splits its key (`key, sub = split(key)`) and draws `categorical(logprobs / T, sub)`.
  - In `src/engine.cpp`: the opaque structs `omlx_engine { std::thread::id thread; LlamaModel model; DecodeBatch batch; std::unordered_map<uint64_t, omlx_seq*> rows; uint64_t next_uid; size_t live_seqs; std::vector<StepEvent> events; }` and `omlx_seq { omlx_engine* engine; SeqState state; bool attached; }`, the anonymous-namespace helpers `require_struct`, `require`, `require_thread`, `require_detached`, `dtype_code`, `cache_tokens`, `layer_pointers`, `ensure_cache`, and these ABI functions: `omlx_abi_version`, `omlx_last_error`, `omlx_rt_init`, `omlx_rt_memory`, `omlx_engine_load`, `omlx_engine_describe`, `omlx_engine_free`, `omlx_seq_new`, `omlx_seq_free`, `omlx_prefill`, `omlx_batch_insert`, `omlx_decode_step`, `omlx_batch_remove`. Uids count from 0 per engine. The error messages are exact and tested later: `"<struct> is null"`, `"<struct> has a struct_size that is too small"`, `"called from a thread that is not the engine thread"`, `"sequence is in the decode batch"`, `"sequences of this engine are still alive"`, `"max_tokens must be greater than 0"`, `"temperature must not be negative"`, `"prefill needs at least one token"`, `"token is out of range"`, `"sequence belongs to another engine"`, `"event buffer is smaller than the batch"`, `"uid is not in the decode batch"`.
  - Task 6 adds `struct omlx_payload` and the four cache functions to the same file (between the `omlx_seq` struct and `namespace {`, and before `}  // extern "C"`).

- [ ] **Step 1: Write the failing tests**

Create `native/engine/tests/abi_c11.c` (the header must compile as C11 with `-Wpedantic -Werror`; `engine.cpp` compiles it as C++20):

```c
/* SPDX-License-Identifier: Apache-2.0 */
#include "omlx_engine.h"

_Static_assert(sizeof(omlx_status) == 4, "omlx_status is 32 bits");
_Static_assert(offsetof(omlx_token_event, struct_size) == 0, "struct_size comes first");

int main(void) { return omlx_abi_version() == OMLX_ENGINE_ABI_VERSION ? 0 : 1; }
```

Create `native/engine/tests/test_engine_parity.cpp`. `staggered_batch_matches_mlx_lm` replays all 84 calls of `batch.jsonl` (80 with events, up to 3 rows, inserts at calls 0, 3, 7, 45, 46, a remove at call 40, STOP at call 55, LENGTH at calls 33, 58, 80); `mixed_greedy_and_sampled_rows_keep_their_own_tokens` covers Review Focus item 1:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <cmath>
#include <map>
#include <string>

#include "check.h"
#include "omlx_engine.h"

using omlx::json::Value;

#define CHECK_OK(call)                                                            \
  do {                                                                            \
    omlx_status status_ = (call);                                                 \
    if (status_ != OMLX_OK) {                                                     \
      std::fprintf(stderr, "%s:%d: %s returned %d: %s\n", __FILE__, __LINE__, #call, \
                   status_, omlx_last_error());                                   \
      std::exit(1);                                                               \
    }                                                                             \
  } while (0)

static omlx_engine* load_engine(const std::string& name) {
  std::string dir = golden_path(name);
  omlx_load_params params{sizeof(omlx_load_params), 0, dir.c_str()};
  omlx_engine* engine = nullptr;
  CHECK_OK(omlx_engine_load(&params, &engine));
  return engine;
}

static omlx_seq* new_seq(omlx_engine* engine, uint32_t max_tokens,
                         const std::vector<uint32_t>& stop = {}, float temperature = 0.0f,
                         uint64_t seed = 0) {
  omlx_seq_params params{sizeof(omlx_seq_params), max_tokens, temperature, 0, seed,
                         stop.data(), stop.size()};
  omlx_seq* seq = nullptr;
  CHECK_OK(omlx_seq_new(engine, &params, &seq));
  return seq;
}

/** Prefills all but the last prompt token and inserts the sequence with the last one. */
static uint64_t start(omlx_engine* engine, omlx_seq* seq, const std::vector<uint32_t>& prompt) {
  if (prompt.size() > 1) {
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    CHECK_OK(omlx_prefill(seq, prompt.data(), prompt.size() - 1, &result));
    CHECK(result.cache_tokens == prompt.size() - 1);
  }
  uint64_t uid = 0;
  CHECK_OK(omlx_batch_insert(engine, seq, prompt.back(), &uid));
  return uid;
}

static std::vector<omlx_token_event> step(omlx_engine* engine) {
  std::vector<omlx_token_event> events(8);
  size_t n = 0;
  CHECK_OK(omlx_decode_step(engine, events.data(), events.size(), &n));
  events.resize(n);
  return events;
}

static uint32_t finish_code(const Value& v) {
  if (v.is_null()) return OMLX_FINISH_NONE;
  return v.as_string() == "stop" ? OMLX_FINISH_STOP : OMLX_FINISH_LENGTH;
}

static void greedy_matches_mlx_lm() {
  Value golden = read_jsonl("greedy.jsonl").at(0);
  std::vector<uint32_t> prompt = tokens_of(*golden.find("prompt"));
  std::vector<uint32_t> want = tokens_of(*golden.find("tokens"));
  const auto& want_logprobs = golden.find("logprobs")->as_array();
  CHECK(want.size() == 80);
  CHECK(want_logprobs.size() == 4);

  omlx_engine* engine = load_engine("model");
  omlx_seq* seq = new_seq(engine, 80);
  uint64_t uid = start(engine, seq, prompt);
  for (size_t i = 0; i < want.size(); ++i) {
    auto events = step(engine);
    CHECK(events.size() == 1);
    CHECK(events[0].struct_size == sizeof(omlx_token_event));
    CHECK(events[0].uid == uid);
    CHECK(events[0].token == want[i]);
    CHECK(events[0].cache_tokens == prompt.size() + i + 1);
    CHECK(events[0].finish == (i + 1 == want.size() ? OMLX_FINISH_LENGTH : OMLX_FINISH_NONE));
    if (i < want_logprobs.size()) {
      std::vector<float> expected = floats_of(want_logprobs[i]);
      CHECK(expected.size() == 64);
      for (size_t t = 0; t < expected.size(); ++t) {
        CHECK(std::fabs(events[0].logprobs[t] - expected[t]) < 1e-4f);
      }
    }
  }
  CHECK(step(engine).empty());
  CHECK_OK(omlx_seq_free(seq));
  CHECK_OK(omlx_engine_free(engine));
}

static void staggered_batch_matches_mlx_lm() {
  std::map<uint64_t, std::vector<uint32_t>> prompts;
  std::map<uint64_t, omlx_seq*> seqs;
  omlx_engine* engine = load_engine("model");
  size_t calls = 0;
  size_t steps_with_events = 0;
  size_t widest = 0;

  for (const Value& record : read_jsonl("batch.jsonl")) {
    if (record.find("record")->as_string() == "sequence") {
      uint64_t uid = static_cast<uint64_t>(record.find("uid")->as_number());
      prompts[uid] = tokens_of(*record.find("prompt"));
      seqs[uid] = new_seq(engine, static_cast<uint32_t>(record.find("max_tokens")->as_number()),
                          tokens_of(*record.find("stop_tokens")));
      continue;
    }
    for (uint32_t uid : tokens_of(*record.find("remove"))) {
      omlx_seq* detached = nullptr;
      CHECK_OK(omlx_batch_remove(engine, uid, &detached));
      CHECK(detached == seqs[uid]);
    }
    auto events = step(engine);
    const auto& want = record.find("events")->as_array();
    CHECK(events.size() == want.size());
    for (size_t i = 0; i < want.size(); ++i) {
      CHECK(events[i].uid == static_cast<uint64_t>(want[i].find("uid")->as_number()));
      CHECK(events[i].token == static_cast<uint32_t>(want[i].find("token")->as_number()));
      CHECK(events[i].finish == finish_code(*want[i].find("finish")));
    }
    for (uint32_t uid : tokens_of(*record.find("insert"))) {
      CHECK(start(engine, seqs[uid], prompts[uid]) == uid);
    }
    ++calls;
    steps_with_events += events.empty() ? 0 : 1;
    widest = std::max(widest, events.size());
  }
  CHECK(calls == 84);
  CHECK(steps_with_events == 80);
  CHECK(widest == 3);
  for (auto& [uid, seq] : seqs) CHECK_OK(omlx_seq_free(seq));
  CHECK_OK(omlx_engine_free(engine));
}

static void seeded_temperature_matches_the_reference_key_chain() {
  Value golden = read_jsonl("sampled.jsonl").at(0);
  std::vector<uint32_t> prompt = tokens_of(*golden.find("prompt"));
  std::vector<uint32_t> want = tokens_of(*golden.find("tokens"));
  CHECK(want.size() == 40);

  omlx_engine* engine = load_engine("model");
  for (int run = 0; run < 2; ++run) {
    omlx_seq* seq = new_seq(engine, 40, {},
                            static_cast<float>(golden.find("temperature")->as_number()),
                            static_cast<uint64_t>(golden.find("seed")->as_number()));
    start(engine, seq, prompt);
    for (uint32_t token : want) {
      auto events = step(engine);
      CHECK(events.size() == 1);
      CHECK(events[0].token == token);
    }
    CHECK_OK(omlx_seq_free(seq));
  }
  CHECK_OK(omlx_engine_free(engine));
}

static void mixed_greedy_and_sampled_rows_keep_their_own_tokens() {
  Value greedy = read_jsonl("greedy.jsonl").at(0);
  Value sampled = read_jsonl("sampled.jsonl").at(0);
  std::vector<uint32_t> greedy_want = tokens_of(*greedy.find("tokens"));
  std::vector<uint32_t> sampled_want = tokens_of(*sampled.find("tokens"));

  omlx_engine* engine = load_engine("model");
  omlx_seq* g = new_seq(engine, 80);
  omlx_seq* s = new_seq(engine, 40, {}, static_cast<float>(sampled.find("temperature")->as_number()),
                        static_cast<uint64_t>(sampled.find("seed")->as_number()));
  uint64_t greedy_uid = start(engine, g, tokens_of(*greedy.find("prompt")));
  uint64_t sampled_uid = start(engine, s, tokens_of(*sampled.find("prompt")));
  std::vector<uint32_t> greedy_got;
  std::vector<uint32_t> sampled_got;
  for (size_t i = 0; i < greedy_want.size(); ++i) {
    for (const omlx_token_event& e : step(engine)) {
      (e.uid == greedy_uid ? greedy_got : sampled_got).push_back(e.token);
      CHECK(e.uid == greedy_uid || e.uid == sampled_uid);
    }
  }
  CHECK(greedy_got == greedy_want);
  CHECK(sampled_got == sampled_want);
  CHECK_OK(omlx_seq_free(g));
  CHECK_OK(omlx_seq_free(s));
  CHECK_OK(omlx_engine_free(engine));
}

int main() {
  greedy_matches_mlx_lm();
  staggered_batch_matches_mlx_lm();
  seeded_temperature_matches_the_reference_key_chain();
  mixed_greedy_and_sampled_rows_keep_their_own_tokens();
  std::puts("test_engine_parity ok");
  return 0;
}
```

Replace `native/engine/tests/CMakeLists.txt` with:

```cmake
# SPDX-License-Identifier: Apache-2.0
set(OMLX_GOLDEN_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../tests/conformance/goldens/unit/engine"
    CACHE PATH "Directory that holds the engine goldens")

add_executable(abi_c11 abi_c11.c)
target_link_libraries(abi_c11 PRIVATE omlx_engine)
target_compile_options(abi_c11 PRIVATE -Wall -Wextra -Wpedantic -Werror)
add_test(NAME abi_c11 COMMAND abi_c11)

foreach(name test_json test_kv_cache test_llama test_engine_parity)
  add_executable(${name} ${name}.cpp)
  target_link_libraries(${name} PRIVATE omlx_engine)
  target_include_directories(${name} PRIVATE ../src)
  target_compile_definitions(${name} PRIVATE OMLX_GOLDEN_DIR="${OMLX_GOLDEN_DIR}")
  target_compile_options(${name} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  add_test(NAME ${name} COMMAND ${name})
endforeach()
```

- [ ] **Step 2: Build to verify it fails**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 -k 0`
Expected: FAIL at link time: `abi_c11.c:7: undefined reference to 'omlx_abi_version'` and `undefined reference to 'omlx_engine_load'` (and the other ABI functions) from `test_engine_parity.cpp`.

- [ ] **Step 3: Implement the decode batch**

Create `native/engine/src/batch.h`:

```cpp
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <cstdint>
#include <optional>
#include <vector>

#include "kv_cache.h"
#include "llama.h"

namespace omlx {

/** Per-sequence state that travels with a row through the decode batch. */
struct SeqState {
  uint32_t max_tokens = 0;
  float temperature = 0.0f;
  std::vector<uint32_t> stop_tokens;
  std::optional<mx::array> key;
  std::vector<KVCache> cache;
  uint32_t generated = 0;
};

struct StepEvent {
  uint64_t uid;
  uint32_t token;
  uint32_t finish;
  uint32_t cache_tokens;
  const float* logprobs;
};

/**
 * The rows that are decoding. Mirrors mlx-lm's GenerationBatch: every row has
 * one sampled token that the next step returns and feeds to the model.
 */
class DecodeBatch {
 public:
  explicit DecodeBatch(const LlamaModel& model) : model_(model) {}

  size_t size() const { return rows_.size(); }

  /** Takes the cache out of seq, feeds last_token and samples the first token. */
  void insert(uint64_t uid, SeqState* seq, uint32_t last_token);
  /** One step for all rows. Finished rows leave the batch with their cache restored. */
  void step(std::vector<StepEvent>& events);
  /** Takes the row out; its cache goes back to its sequence. uid must be in the batch. */
  void remove(uint64_t uid);

 private:
  struct Row {
    uint64_t uid;
    SeqState* seq;
  };

  mx::array sample(const std::vector<Row>& rows, const mx::array& logprobs) const;
  void detach(int row);
  void keep_rows(const std::vector<int>& keep);

  const LlamaModel& model_;
  std::vector<Row> rows_;
  std::vector<BatchKVCache> cache_;
  std::optional<mx::array> next_tokens_;
  std::vector<mx::array> next_logprobs_;
  std::vector<mx::array> current_logprobs_;
};

}  // namespace omlx
```

Create `native/engine/src/batch.cpp`. Order matters for parity with `BatchGenerator`: the next step's tokens are computed and queued with `mx::async_eval` before the current tokens are read back, and a finished row is detached before `keep_rows` filters the batch:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include "batch.h"

#include <algorithm>

#include "omlx_engine.h"

namespace omlx {

namespace {

std::vector<LayerCache*> layer_pointers(std::vector<BatchKVCache>& caches) {
  std::vector<LayerCache*> out;
  for (BatchKVCache& c : caches) out.push_back(&c);
  return out;
}

std::vector<mx::array> split_rows(const mx::array& a) {
  std::vector<mx::array> out;
  for (int r = 0; r < a.shape(0); ++r) out.push_back(mx::take(a, r, 0));
  return out;
}

}  // namespace

mx::array DecodeBatch::sample(const std::vector<Row>& rows, const mx::array& logprobs) const {
  bool all_greedy = std::all_of(rows.begin(), rows.end(),
                                [](const Row& r) { return r.seq->temperature == 0.0f; });
  if (all_greedy) return mx::argmax(logprobs, -1);

  std::vector<mx::array> picks;
  for (size_t r = 0; r < rows.size(); ++r) {
    SeqState& seq = *rows[r].seq;
    int row = static_cast<int>(r);
    auto lp = mx::slice(logprobs, {row, 0}, {row + 1, logprobs.shape(1)});
    if (seq.temperature == 0.0f) {
      picks.push_back(mx::argmax(lp, -1));
      continue;
    }
    auto [next_key, sub_key] = mx::random::split(*seq.key);
    seq.key = next_key;
    auto scaled = mx::multiply(lp, mx::array(1.0f / seq.temperature));
    picks.push_back(mx::random::categorical(scaled, -1, sub_key));
  }
  return mx::concatenate(picks, 0);
}

void DecodeBatch::insert(uint64_t uid, SeqState* seq, uint32_t last_token) {
  std::vector<BatchKVCache> sub;
  for (const KVCache& c : seq->cache) sub.push_back(BatchKVCache::from_single(c));
  seq->cache.clear();

  std::vector<Row> rows = {Row{uid, seq}};
  int32_t token = static_cast<int32_t>(last_token);
  auto inputs = mx::array(&token, {1, 1}, mx::int32);
  auto logits = model_.forward(inputs, layer_pointers(sub));
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  auto sampled = sample(rows, logprobs);

  std::vector<mx::array> pending = {sampled, logprobs};
  if (seq->key) pending.push_back(*seq->key);
  mx::async_eval(pending);

  if (rows_.empty()) {
    cache_ = std::move(sub);
    next_tokens_ = sampled;
  } else {
    for (size_t l = 0; l < cache_.size(); ++l) cache_[l].extend(sub[l]);
    next_tokens_ = mx::concatenate({*next_tokens_, sampled}, 0);
  }
  next_logprobs_.push_back(mx::take(logprobs, 0, 0));
  rows_.push_back(rows[0]);
}

void DecodeBatch::step(std::vector<StepEvent>& events) {
  events.clear();
  if (rows_.empty()) return;

  auto current_tokens = *next_tokens_;
  current_logprobs_ = std::move(next_logprobs_);

  auto logits = model_.forward(mx::expand_dims(current_tokens, 1), layer_pointers(cache_));
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  next_tokens_ = sample(rows_, logprobs);
  next_logprobs_ = split_rows(logprobs);

  std::vector<mx::array> pending = {*next_tokens_};
  pending.insert(pending.end(), next_logprobs_.begin(), next_logprobs_.end());
  for (const Row& r : rows_) {
    if (r.seq->key) pending.push_back(*r.seq->key);
  }
  mx::async_eval(pending);

  std::vector<mx::array> ready = {current_tokens};
  ready.insert(ready.end(), current_logprobs_.begin(), current_logprobs_.end());
  mx::eval(ready);

  auto tokens = mx::astype(current_tokens, mx::uint32);
  mx::eval(tokens);
  const uint32_t* host = tokens.data<uint32_t>();

  std::vector<int> keep;
  for (size_t r = 0; r < rows_.size(); ++r) {
    SeqState& seq = *rows_[r].seq;
    uint32_t token = host[r];
    seq.generated += 1;
    uint32_t finish = OMLX_FINISH_NONE;
    if (seq.generated >= seq.max_tokens) finish = OMLX_FINISH_LENGTH;
    if (std::find(seq.stop_tokens.begin(), seq.stop_tokens.end(), token) !=
        seq.stop_tokens.end()) {
      finish = OMLX_FINISH_STOP;
    }
    events.push_back(StepEvent{rows_[r].uid, token, finish,
                               static_cast<uint32_t>(cache_.front().offset[r]),
                               current_logprobs_[r].data<float>()});
    if (finish == OMLX_FINISH_NONE) {
      keep.push_back(static_cast<int>(r));
    } else {
      detach(static_cast<int>(r));
    }
  }
  if (keep.size() < rows_.size()) keep_rows(keep);
}

void DecodeBatch::remove(uint64_t uid) {
  auto it = std::find_if(rows_.begin(), rows_.end(),
                         [uid](const Row& r) { return r.uid == uid; });
  int row = static_cast<int>(it - rows_.begin());
  detach(row);
  std::vector<int> keep;
  for (int r = 0; r < static_cast<int>(rows_.size()); ++r) {
    if (r != row) keep.push_back(r);
  }
  keep_rows(keep);
}

void DecodeBatch::detach(int row) {
  SeqState& seq = *rows_[row].seq;
  std::vector<mx::array> state;
  for (const BatchKVCache& c : cache_) {
    seq.cache.push_back(c.extract(row));
    state.push_back(*seq.cache.back().keys);
    state.push_back(*seq.cache.back().values);
  }
  mx::eval(state);
}

void DecodeBatch::keep_rows(const std::vector<int>& keep) {
  if (keep.empty()) {
    rows_.clear();
    cache_.clear();
    next_tokens_.reset();
    next_logprobs_.clear();
    return;
  }
  std::vector<Row> rows;
  std::vector<mx::array> logprobs;
  for (int r : keep) {
    rows.push_back(rows_[r]);
    logprobs.push_back(next_logprobs_[r]);
  }
  rows_ = std::move(rows);
  next_logprobs_ = std::move(logprobs);
  for (BatchKVCache& c : cache_) c.filter(keep);
  next_tokens_ = mx::take(*next_tokens_, mx::array(keep.data(), {static_cast<int>(keep.size())},
                                                 mx::int32), 0);
}

}  // namespace omlx
```

- [ ] **Step 4: Implement the ABI core**

Create `native/engine/src/engine.cpp`. Every exported function body runs inside `omlx::guard`, so no exception crosses; every function that takes an engine or a sequence calls `require_thread` first, before it reads any other argument:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#include "batch.h"
#include "error.h"
#include "llama.h"
#include "omlx_engine.h"

namespace mx = mlx::core;
using omlx::Error;

struct omlx_engine {
  explicit omlx_engine(omlx::LlamaModel m)
      : thread(std::this_thread::get_id()), model(std::move(m)), batch(model) {}

  std::thread::id thread;
  omlx::LlamaModel model;
  omlx::DecodeBatch batch;
  std::unordered_map<uint64_t, omlx_seq*> rows;
  uint64_t next_uid = 0;
  size_t live_seqs = 0;
  std::vector<omlx::StepEvent> events;
};

struct omlx_seq {
  omlx_engine* engine;
  omlx::SeqState state;
  bool attached = false;
};

namespace {

template <typename T>
void require_struct(const T* p, const char* what) {
  if (!p) throw Error(OMLX_E_INVALID, std::string(what) + " is null");
  if (p->struct_size < sizeof(T)) {
    throw Error(OMLX_E_INVALID, std::string(what) + " has a struct_size that is too small");
  }
}

void require(bool ok, const char* message) {
  if (!ok) throw Error(OMLX_E_INVALID, message);
}

void require_thread(const omlx_engine* engine) {
  if (!engine) throw Error(OMLX_E_INVALID, "engine is null");
  if (engine->thread != std::this_thread::get_id()) {
    throw Error(OMLX_E_WRONG_THREAD, "called from a thread that is not the engine thread");
  }
}

void require_detached(const omlx_seq* seq) {
  if (!seq) throw Error(OMLX_E_INVALID, "sequence is null");
  require_thread(seq->engine);
  require(!seq->attached, "sequence is in the decode batch");
}

uint32_t dtype_code(mx::Dtype dtype) {
  if (dtype == mx::float16) return OMLX_DTYPE_FLOAT16;
  if (dtype == mx::bfloat16) return OMLX_DTYPE_BFLOAT16;
  return OMLX_DTYPE_FLOAT32;
}

uint32_t cache_tokens(const omlx_seq* seq) {
  return seq->state.cache.empty() ? 0u : static_cast<uint32_t>(seq->state.cache.front().offset);
}

std::vector<omlx::LayerCache*> layer_pointers(std::vector<omlx::KVCache>& caches) {
  std::vector<omlx::LayerCache*> out;
  for (omlx::KVCache& c : caches) out.push_back(&c);
  return out;
}

void ensure_cache(omlx_seq* seq) {
  if (seq->state.cache.empty()) {
    seq->state.cache.resize(static_cast<size_t>(seq->engine->model.config().num_hidden_layers));
  }
}

}  // namespace

extern "C" {

uint32_t omlx_abi_version(void) { return OMLX_ENGINE_ABI_VERSION; }

const char* omlx_last_error(void) { return omlx::last_error(); }

omlx_status omlx_rt_init(const omlx_rt_config* cfg) {
  return omlx::guard([&] {
    require_struct(cfg, "omlx_rt_config");
    if (cfg->memory_limit_bytes) mx::set_memory_limit(cfg->memory_limit_bytes);
    if (cfg->cache_limit_bytes) mx::set_cache_limit(cfg->cache_limit_bytes);
  });
}

omlx_status omlx_rt_memory(omlx_memory_stats* out) {
  return omlx::guard([&] {
    require_struct(out, "omlx_memory_stats");
    out->active_bytes = mx::get_active_memory();
    out->cache_bytes = mx::get_cache_memory();
    out->peak_bytes = mx::get_peak_memory();
  });
}

omlx_status omlx_engine_load(const omlx_load_params* params, omlx_engine** out) {
  return omlx::guard([&] {
    require_struct(params, "omlx_load_params");
    require(params->model_dir != nullptr, "model_dir is null");
    require(out != nullptr, "out is null");
    *out = new omlx_engine(omlx::LlamaModel::load(params->model_dir));
  });
}

omlx_status omlx_engine_describe(const omlx_engine* engine, omlx_engine_info* out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_struct(out, "omlx_engine_info");
    const omlx::LlamaConfig& c = engine->model.config();
    mx::Dtype dtype = engine->model.dtype();
    out->vocab_size = static_cast<uint32_t>(c.vocab_size);
    out->num_layers = static_cast<uint32_t>(c.num_hidden_layers);
    out->hidden_size = static_cast<uint32_t>(c.hidden_size);
    out->num_kv_heads = static_cast<uint32_t>(c.num_key_value_heads);
    out->head_dim = static_cast<uint32_t>(c.head_dim);
    out->kv_dtype = dtype_code(dtype);
    out->reserved = 0;
    out->kv_bytes_per_token = 2ull * static_cast<uint64_t>(c.num_hidden_layers) *
                              static_cast<uint64_t>(c.num_key_value_heads) *
                              static_cast<uint64_t>(c.head_dim) * dtype.size();
  });
}

omlx_status omlx_engine_free(omlx_engine* engine) {
  return omlx::guard([&] {
    require_thread(engine);
    require(engine->live_seqs == 0, "sequences of this engine are still alive");
    delete engine;
  });
}

omlx_status omlx_seq_new(omlx_engine* engine, const omlx_seq_params* params, omlx_seq** out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_struct(params, "omlx_seq_params");
    require(out != nullptr, "out is null");
    require(params->max_tokens > 0, "max_tokens must be greater than 0");
    require(params->temperature >= 0.0f, "temperature must not be negative");
    require(params->n_stop_tokens == 0 || params->stop_tokens != nullptr, "stop_tokens is null");
    auto seq = new omlx_seq{engine, {}, false};
    seq->state.max_tokens = params->max_tokens;
    seq->state.temperature = params->temperature;
    seq->state.stop_tokens.assign(params->stop_tokens,
                                  params->stop_tokens + params->n_stop_tokens);
    if (params->temperature > 0.0f) seq->state.key = mx::random::key(params->seed);
    engine->live_seqs += 1;
    *out = seq;
  });
}

omlx_status omlx_seq_free(omlx_seq* seq) {
  return omlx::guard([&] {
    require_detached(seq);
    seq->engine->live_seqs -= 1;
    delete seq;
  });
}

omlx_status omlx_prefill(omlx_seq* seq, const uint32_t* tokens, size_t n_tokens,
                         omlx_prefill_result* out) {
  return omlx::guard([&] {
    require_detached(seq);
    require_struct(out, "omlx_prefill_result");
    require(tokens != nullptr && n_tokens > 0, "prefill needs at least one token");
    const uint32_t vocab = static_cast<uint32_t>(seq->engine->model.config().vocab_size);
    for (size_t i = 0; i < n_tokens; ++i) require(tokens[i] < vocab, "token is out of range");
    if (n_tokens > static_cast<size_t>(INT32_MAX) - cache_tokens(seq)) {
      throw Error(OMLX_E_OVERFLOW, "sequence is too long");
    }
    ensure_cache(seq);
    auto input = mx::array(tokens, {1, static_cast<int>(n_tokens)}, mx::uint32);
    auto logits = seq->engine->model.forward(input, layer_pointers(seq->state.cache));
    std::vector<mx::array> state;
    for (const omlx::KVCache& c : seq->state.cache) {
      state.push_back(*c.keys);
      state.push_back(*c.values);
    }
    mx::eval(state);
    out->cache_tokens = cache_tokens(seq);
  });
}

omlx_status omlx_batch_insert(omlx_engine* engine, omlx_seq* seq, uint32_t last_token,
                              uint64_t* uid_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_detached(seq);
    require(seq->engine == engine, "sequence belongs to another engine");
    require(uid_out != nullptr, "uid_out is null");
    require(last_token < static_cast<uint32_t>(engine->model.config().vocab_size),
            "token is out of range");
    ensure_cache(seq);
    uint64_t uid = engine->next_uid;
    engine->batch.insert(uid, &seq->state, last_token);
    engine->next_uid += 1;
    engine->rows.emplace(uid, seq);
    seq->attached = true;
    *uid_out = uid;
  });
}

omlx_status omlx_decode_step(omlx_engine* engine, omlx_token_event* out, size_t cap,
                             size_t* n_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require(n_out != nullptr, "n_out is null");
    size_t rows = engine->batch.size();
    *n_out = rows;
    if (cap < rows) throw Error(OMLX_E_OVERFLOW, "event buffer is smaller than the batch");
    require(out != nullptr || rows == 0, "out is null");
    engine->batch.step(engine->events);
    for (size_t i = 0; i < engine->events.size(); ++i) {
      const omlx::StepEvent& e = engine->events[i];
      out[i] = omlx_token_event{sizeof(omlx_token_event), e.token, e.uid, e.finish,
                                e.cache_tokens, e.logprobs};
      if (e.finish != OMLX_FINISH_NONE) {
        auto row = engine->rows.find(e.uid);
        row->second->attached = false;
        engine->rows.erase(row);
      }
    }
  });
}

omlx_status omlx_batch_remove(omlx_engine* engine, uint64_t uid, omlx_seq** detached_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require(detached_out != nullptr, "detached_out is null");
    auto row = engine->rows.find(uid);
    require(row != engine->rows.end(), "uid is not in the decode batch");
    engine->batch.remove(uid);
    row->second->attached = false;
    *detached_out = row->second;
    engine->rows.erase(row);
  });
}

}  // extern "C"
```

In `native/engine/CMakeLists.txt`, the library sources become (final list):

```cmake
add_library(omlx_engine STATIC
  src/batch.cpp
  src/engine.cpp
  src/error.cpp
  src/json.cpp
  src/kv_cache.cpp
  src/llama.cpp
  src/nn.cpp)
```

- [ ] **Step 5: Build and run the tests**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`
Expected: `100% tests passed, 0 tests failed out of 5` (`abi_c11`, `test_json`, `test_kv_cache`, `test_llama`, `test_engine_parity`).

- [ ] **Step 6: Commit**

```bash
git add native/engine/CMakeLists.txt native/engine/src native/engine/tests
git commit -m "feat(engine): batched decode and the omlx_engine.h core

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 6: Cache extract and restore, contract tests, sanitizers

**Model:** opus
**Chain:** engine
**Depends on:** 5

**Files:**
- Modify: `native/engine/src/engine.cpp` (includes, `struct omlx_payload`, four ABI functions)
- Modify: `native/engine/tests/CMakeLists.txt` (one test name)
- Modify: `native/engine/tests/test_engine_parity.cpp` (restore parity test)
- Test: `native/engine/tests/test_engine_contract.cpp`

**Interfaces:**
- Consumes: everything Task 5 put in `src/engine.cpp` (`require_detached`, `require_struct`, `require`, `dtype_code`, `cache_tokens`, `omlx_seq::state.cache`, `omlx::KVCache`), and in `tests/test_engine_parity.cpp` the helpers `load_engine`, `new_seq`, `start`, `step`, `CHECK_OK`.
- Produces (used by Tasks 7 to 9): `omlx_cache_extract`, `omlx_payload_views`, `omlx_payload_release`, `omlx_cache_restore` with these exact behaviours: extract needs a detached sequence and `tok_begin < tok_end <= cache_tokens` (`OMLX_CACHE_END` means `cache_tokens`), else `OMLX_E_INVALID` `"token range is outside the cache"`; the payload owns host copies named `layers.<i>.keys`/`layers.<i>.values`, shape `[1, kv_heads, tokens, head_dim]`, keys first per layer, and may be read and released on any thread after the engine is freed. Restore needs a detached sequence with an empty cache (`"sequence cache is not empty"`) and at least one block (`"restore needs at least one block"`); a block must hold exactly `2 * num_layers` views of the model dtype, shape and byte size, with the same nonzero token count in every view, else `OMLX_E_CACHE_CORRUPT` with one of `"cache block does not hold two tensors per layer"`, `"cache block has the wrong dtype"`, `"cache block has the wrong shape"`, `"cache block has uneven token counts"`, `"cache block has the wrong byte size"`; the bytes are copied, view names are not read, and a failed restore leaves the cache empty.

- [ ] **Step 1: Write the failing tests**

Create `native/engine/tests/test_engine_contract.cpp`. It pins status codes and messages for misuse, the thread check of every engine and sequence function, payload lifetime across threads, and (Review Focus item 3) float16 and bfloat16 checkpoints:

```cpp
// SPDX-License-Identifier: Apache-2.0
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <thread>
#include <unordered_map>

#include "mlx/mlx.h"

#include "check.h"
#include "omlx_engine.h"

#define CHECK_STATUS(call, want)                                                  \
  do {                                                                            \
    omlx_status status_ = (call);                                                 \
    if (status_ != (want)) {                                                      \
      std::fprintf(stderr, "%s:%d: %s returned %d (%s), want %s\n", __FILE__, __LINE__, \
                   #call, status_, omlx_last_error(), #want);                     \
      std::exit(1);                                                               \
    }                                                                             \
  } while (0)

static omlx_engine* load_engine() {
  std::string dir = golden_path("model");
  omlx_load_params params{sizeof(omlx_load_params), 0, dir.c_str()};
  omlx_engine* engine = nullptr;
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_OK);
  return engine;
}

static omlx_seq* new_seq(omlx_engine* engine, uint32_t max_tokens) {
  omlx_seq_params params{sizeof(omlx_seq_params), max_tokens, 0.0f, 0, 0, nullptr, 0};
  omlx_seq* seq = nullptr;
  CHECK_STATUS(omlx_seq_new(engine, &params, &seq), OMLX_OK);
  return seq;
}

static void runtime_calls_work_without_an_engine() {
  CHECK(omlx_abi_version() == 0);
  omlx_rt_config config{sizeof(omlx_rt_config), 0, 0, 0};
  CHECK_STATUS(omlx_rt_init(&config), OMLX_OK);
  CHECK(std::strcmp(omlx_last_error(), "") == 0);
  config.struct_size = 4;
  CHECK_STATUS(omlx_rt_init(&config), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "omlx_rt_config has a struct_size that is too small") == 0);
  CHECK_STATUS(omlx_rt_init(nullptr), OMLX_E_INVALID);

  omlx_memory_stats stats{sizeof(omlx_memory_stats), 0, 0, 0, 0};
  omlx_engine* engine = load_engine();
  CHECK_STATUS(omlx_rt_memory(&stats), OMLX_OK);
  CHECK(stats.active_bytes >= 82560);
  CHECK(stats.peak_bytes >= stats.active_bytes);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void load_reports_bad_model_directories() {
  omlx_engine* engine = nullptr;
  std::string missing = golden_path("does-not-exist");
  omlx_load_params params{sizeof(omlx_load_params), 0, missing.c_str()};
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_E_INVALID);
  CHECK(engine == nullptr);
  CHECK(std::string(omlx_last_error()).find("config.json") != std::string::npos);

  namespace fs = std::filesystem;
  fs::path dir = fs::temp_directory_path() / "omlx-engine-contract-unsupported";
  fs::create_directories(dir);
  std::ofstream(dir / "config.json") << "{\"model_type\": \"qwen3\"}";
  std::string unsupported = dir.string();
  params.model_dir = unsupported.c_str();
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_UNSUPPORTED);
  CHECK(std::strcmp(omlx_last_error(), "model_type qwen3 is not supported") == 0);
  fs::remove_all(dir);

  params.model_dir = nullptr;
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_E_INVALID);
}

static void describe_reports_the_model_geometry() {
  omlx_engine* engine = load_engine();
  omlx_engine_info info{};
  info.struct_size = sizeof(omlx_engine_info);
  CHECK_STATUS(omlx_engine_describe(engine, &info), OMLX_OK);
  CHECK(info.vocab_size == 64);
  CHECK(info.num_layers == 2);
  CHECK(info.hidden_size == 32);
  CHECK(info.num_kv_heads == 2);
  CHECK(info.head_dim == 8);
  CHECK(info.kv_dtype == OMLX_DTYPE_FLOAT32);
  CHECK(info.kv_bytes_per_token == 256);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void foreign_thread_calls_are_refused() {
  omlx_engine* engine = load_engine();
  omlx_seq* seq = new_seq(engine, 4);
  omlx_status statuses[7] = {};
  std::string message;
  std::thread other([&] {
    omlx_engine_info info{};
    info.struct_size = sizeof(omlx_engine_info);
    statuses[0] = omlx_engine_describe(engine, &info);
    omlx_seq_params params{sizeof(omlx_seq_params), 4, 0.0f, 0, 0, nullptr, 0};
    omlx_seq* created = nullptr;
    statuses[1] = omlx_seq_new(engine, &params, &created);
    uint32_t token = 1;
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    statuses[2] = omlx_prefill(seq, &token, 1, &result);
    uint64_t uid = 0;
    statuses[3] = omlx_batch_insert(engine, seq, 1, &uid);
    omlx_token_event event{};
    size_t n = 0;
    statuses[4] = omlx_decode_step(engine, &event, 1, &n);
    message = omlx_last_error();
    statuses[5] = omlx_seq_free(seq);
    statuses[6] = omlx_engine_free(engine);
  });
  other.join();
  for (omlx_status status : statuses) CHECK(status == OMLX_E_WRONG_THREAD);
  CHECK(message == "called from a thread that is not the engine thread");

  uint64_t uid = 0;
  CHECK_STATUS(omlx_batch_insert(engine, seq, 1, &uid), OMLX_OK);
  omlx_seq* detached = nullptr;
  CHECK_STATUS(omlx_batch_remove(engine, uid, &detached), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(seq), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void misuse_is_reported_and_leaves_state_intact() {
  omlx_engine* engine = load_engine();
  omlx_seq* created = nullptr;
  omlx_seq_params zero{sizeof(omlx_seq_params), 0, 0.0f, 0, 0, nullptr, 0};
  CHECK_STATUS(omlx_seq_new(engine, &zero, &created), OMLX_E_INVALID);
  omlx_seq_params cold{sizeof(omlx_seq_params), 4, -1.0f, 0, 0, nullptr, 0};
  CHECK_STATUS(omlx_seq_new(engine, &cold, &created), OMLX_E_INVALID);

  omlx_seq* a = new_seq(engine, 3);
  omlx_seq* b = new_seq(engine, 3);
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  uint32_t out_of_range[2] = {5, 64};
  CHECK_STATUS(omlx_prefill(a, out_of_range, 2, &result), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "token is out of range") == 0);
  CHECK_STATUS(omlx_prefill(a, out_of_range, 0, &result), OMLX_E_INVALID);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(a, 0, OMLX_CACHE_END, &payload), OMLX_E_INVALID);

  uint64_t uid_a = 0;
  uint64_t uid_b = 0;
  CHECK_STATUS(omlx_batch_insert(engine, a, 64, &uid_a), OMLX_E_INVALID);
  CHECK_STATUS(omlx_batch_insert(engine, a, 5, &uid_a), OMLX_OK);
  CHECK_STATUS(omlx_batch_insert(engine, b, 6, &uid_b), OMLX_OK);
  CHECK(uid_a == 0 && uid_b == 1);
  CHECK_STATUS(omlx_batch_insert(engine, a, 5, &uid_a), OMLX_E_INVALID);
  CHECK_STATUS(omlx_prefill(a, out_of_range, 1, &result), OMLX_E_INVALID);
  CHECK_STATUS(omlx_seq_free(a), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "sequence is in the decode batch") == 0);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_E_INVALID);

  omlx_token_event events[2] = {};
  size_t n = 0;
  CHECK_STATUS(omlx_decode_step(engine, events, 1, &n), OMLX_E_OVERFLOW);
  CHECK(n == 2);
  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK(n == 2);
  CHECK(events[0].uid == 0 && events[1].uid == 1);
  CHECK(events[0].cache_tokens == 2 && events[1].cache_tokens == 2);
  CHECK(events[0].finish == OMLX_FINISH_NONE);

  omlx_seq* detached = nullptr;
  CHECK_STATUS(omlx_batch_remove(engine, 7, &detached), OMLX_E_INVALID);
  CHECK_STATUS(omlx_batch_remove(engine, uid_a, &detached), OMLX_OK);
  CHECK(detached == a);
  CHECK_STATUS(omlx_batch_remove(engine, uid_a, &detached), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 1, 1, &payload), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 0, 3, &payload), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 0, OMLX_CACHE_END, &payload), OMLX_OK);
  const omlx_tensor_view* views = nullptr;
  CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);
  CHECK(n == 4 && views[0].shape[2] == 2);
  omlx_payload_release(payload);

  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK(n == 1 && events[0].uid == uid_b && events[0].finish == OMLX_FINISH_LENGTH);
  CHECK_STATUS(omlx_decode_step(engine, nullptr, 0, &n), OMLX_OK);
  CHECK(n == 0);
  CHECK_STATUS(omlx_batch_remove(engine, uid_b, &detached), OMLX_E_INVALID);

  CHECK_STATUS(omlx_seq_free(a), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(b), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void corrupt_blocks_are_rejected() {
  omlx_engine* engine = load_engine();
  omlx_seq* source = new_seq(engine, 4);
  uint32_t prompt[3] = {1, 2, 3};
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  CHECK_STATUS(omlx_prefill(source, prompt, 3, &result), OMLX_OK);
  CHECK(result.cache_tokens == 3);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(source, 0, 3, &payload), OMLX_OK);
  const omlx_tensor_view* views = nullptr;
  size_t n = 0;
  CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);

  omlx_seq* target = new_seq(engine, 4);
  auto restore_with = [&](auto&& damage) {
    std::vector<omlx_tensor_view> copy(views, views + n);
    damage(copy);
    omlx_cache_block block{sizeof(omlx_cache_block), 0, copy.data(), copy.size()};
    return omlx_cache_restore(target, &block, 1);
  };
  CHECK(restore_with([](auto& v) { v[1].dtype = OMLX_DTYPE_FLOAT16; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(std::strcmp(omlx_last_error(), "cache block has the wrong dtype") == 0);
  CHECK(restore_with([](auto& v) { v[0].shape[1] = 4; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[2].shape[2] = 2; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[3].nbytes -= 4; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[3].data = nullptr; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v.pop_back(); }) == OMLX_E_CACHE_CORRUPT);
  CHECK_STATUS(omlx_cache_restore(target, nullptr, 0), OMLX_E_INVALID);

  CHECK(restore_with([](auto&) {}) == OMLX_OK);
  CHECK(restore_with([](auto&) {}) == OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "sequence cache is not empty") == 0);
  omlx_payload* again = nullptr;
  CHECK_STATUS(omlx_cache_extract(target, 0, OMLX_CACHE_END, &again), OMLX_OK);
  const omlx_tensor_view* restored = nullptr;
  size_t m = 0;
  CHECK_STATUS(omlx_payload_views(again, &restored, &m), OMLX_OK);
  CHECK(m == n);
  for (size_t i = 0; i < n; ++i) {
    CHECK(restored[i].nbytes == views[i].nbytes);
    CHECK(std::memcmp(restored[i].data, views[i].data, views[i].nbytes) == 0);
  }
  omlx_payload_release(again);
  omlx_payload_release(payload);
  CHECK_STATUS(omlx_seq_free(source), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(target), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void payloads_outlive_the_engine_on_another_thread() {
  omlx_engine* engine = load_engine();
  omlx_seq* seq = new_seq(engine, 4);
  uint32_t prompt[2] = {9, 8};
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  CHECK_STATUS(omlx_prefill(seq, prompt, 2, &result), OMLX_OK);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(seq, 0, OMLX_CACHE_END, &payload), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(seq), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);

  size_t bytes = 0;
  std::thread reader([&] {
    const omlx_tensor_view* views = nullptr;
    size_t n = 0;
    if (omlx_payload_views(payload, &views, &n) == OMLX_OK) {
      for (size_t i = 0; i < n; ++i) bytes += views[i].nbytes;
    }
    omlx_payload_release(payload);
  });
  reader.join();
  CHECK(bytes == 4u * 2u * 2u * 8u * 4u);
}

static void half_precision_models_keep_their_cache_dtype() {
  namespace fs = std::filesystem;
  namespace mx = mlx::core;
  struct Case {
    mx::Dtype dtype;
    uint32_t code;
    const char* dir;
  };
  for (const Case& c : {Case{mx::float16, OMLX_DTYPE_FLOAT16, "omlx-engine-contract-f16"},
                        Case{mx::bfloat16, OMLX_DTYPE_BFLOAT16, "omlx-engine-contract-bf16"}}) {
    fs::path dir = fs::temp_directory_path() / c.dir;
    fs::remove_all(dir);
    fs::create_directories(dir);
    fs::copy_file(golden_path("model/config.json"), dir / "config.json");
    std::unordered_map<std::string, mx::array> weights;
    for (auto& [name, value] : mx::load_safetensors(golden_path("model/model.safetensors")).first) {
      weights.insert_or_assign(name, mx::astype(value, c.dtype));
    }
    mx::save_safetensors((dir / "model.safetensors").string(), weights);

    std::string path = dir.string();
    omlx_load_params params{sizeof(omlx_load_params), 0, path.c_str()};
    omlx_engine* engine = nullptr;
    CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_OK);
    omlx_engine_info info{};
    info.struct_size = sizeof(omlx_engine_info);
    CHECK_STATUS(omlx_engine_describe(engine, &info), OMLX_OK);
    CHECK(info.kv_dtype == c.code);
    CHECK(info.kv_bytes_per_token == 128);

    omlx_seq* source = new_seq(engine, 4);
    uint32_t prompt[3] = {1, 2, 3};
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    CHECK_STATUS(omlx_prefill(source, prompt, 3, &result), OMLX_OK);
    omlx_payload* payload = nullptr;
    CHECK_STATUS(omlx_cache_extract(source, 0, OMLX_CACHE_END, &payload), OMLX_OK);
    const omlx_tensor_view* views = nullptr;
    size_t n = 0;
    CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);
    CHECK(n == 4);
    for (size_t i = 0; i < n; ++i) {
      CHECK(views[i].dtype == c.code);
      CHECK(views[i].nbytes == 2u * 3u * 8u * 2u);
    }

    omlx_seq* target = new_seq(engine, 4);
    std::vector<omlx_tensor_view> relabeled(views, views + n);
    relabeled[0].dtype = OMLX_DTYPE_FLOAT32;
    omlx_cache_block block{sizeof(omlx_cache_block), 0, relabeled.data(), relabeled.size()};
    CHECK_STATUS(omlx_cache_restore(target, &block, 1), OMLX_E_CACHE_CORRUPT);
    block.views = views;
    CHECK_STATUS(omlx_cache_restore(target, &block, 1), OMLX_OK);
    uint64_t uid = 0;
    CHECK_STATUS(omlx_batch_insert(engine, target, 4, &uid), OMLX_OK);
    omlx_token_event event{};
    CHECK_STATUS(omlx_decode_step(engine, &event, 1, &n), OMLX_OK);
    CHECK(n == 1 && event.cache_tokens == 5 && event.token < 64);

    omlx_payload_release(payload);
    omlx_seq* detached = nullptr;
    CHECK_STATUS(omlx_batch_remove(engine, uid, &detached), OMLX_OK);
    CHECK_STATUS(omlx_seq_free(source), OMLX_OK);
    CHECK_STATUS(omlx_seq_free(target), OMLX_OK);
    CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
    fs::remove_all(dir);
  }
}

int main() {
  runtime_calls_work_without_an_engine();
  load_reports_bad_model_directories();
  describe_reports_the_model_geometry();
  foreign_thread_calls_are_refused();
  misuse_is_reported_and_leaves_state_intact();
  corrupt_blocks_are_rejected();
  payloads_outlive_the_engine_on_another_thread();
  half_precision_models_keep_their_cache_dtype();
  std::puts("test_engine_contract ok");
  return 0;
}
```

In `native/engine/tests/test_engine_parity.cpp`, insert before `int main() {`:

```cpp
struct HostBlock {
  std::vector<std::vector<uint8_t>> data;
  std::vector<omlx_tensor_view> views;
};

static HostBlock copy_out(omlx_seq* seq, uint32_t begin, uint32_t end) {
  omlx_payload* payload = nullptr;
  CHECK_OK(omlx_cache_extract(seq, begin, end, &payload));
  const omlx_tensor_view* views = nullptr;
  size_t n = 0;
  CHECK_OK(omlx_payload_views(payload, &views, &n));
  CHECK(n == 4);
  CHECK(std::string(views[0].name) == "layers.0.keys");
  CHECK(std::string(views[3].name) == "layers.1.values");
  HostBlock block;
  for (size_t i = 0; i < n; ++i) {
    CHECK(views[i].dtype == OMLX_DTYPE_FLOAT32);
    CHECK(views[i].ndim == 4);
    CHECK(views[i].shape[0] == 1 && views[i].shape[1] == 2 && views[i].shape[3] == 8);
    CHECK(views[i].shape[2] == end - begin);
    CHECK(views[i].nbytes == 2u * (end - begin) * 8u * 4u);
    const uint8_t* bytes = static_cast<const uint8_t*>(views[i].data);
    block.data.emplace_back(bytes, bytes + views[i].nbytes);
    block.views.push_back(views[i]);
  }
  omlx_payload_release(payload);
  for (size_t i = 0; i < n; ++i) {
    block.views[i].data = block.data[i].data();
    block.views[i].name = nullptr;
  }
  return block;
}

static void restored_cache_continues_with_identical_tokens() {
  Value golden = read_jsonl("greedy.jsonl").at(0);
  std::vector<uint32_t> prompt = tokens_of(*golden.find("prompt"));
  std::vector<uint32_t> want = tokens_of(*golden.find("tokens"));

  omlx_engine* engine = load_engine("model");
  omlx_seq* first = new_seq(engine, 80);
  uint64_t uid = start(engine, first, prompt);
  uint32_t held = 0;
  for (size_t i = 0; i < 8; ++i) {
    auto events = step(engine);
    CHECK(events[0].token == want[i]);
    held = events[0].cache_tokens;
  }
  CHECK(held == 14);
  omlx_seq* detached = nullptr;
  CHECK_OK(omlx_batch_remove(engine, uid, &detached));
  CHECK(detached == first);

  HostBlock head = copy_out(first, 0, 5);
  HostBlock tail = copy_out(first, 5, held - 1);
  CHECK_OK(omlx_seq_free(first));

  omlx_seq* second = new_seq(engine, 72);
  omlx_cache_block blocks[2] = {
      {sizeof(omlx_cache_block), 0, head.views.data(), head.views.size()},
      {sizeof(omlx_cache_block), 0, tail.views.data(), tail.views.size()},
  };
  CHECK_OK(omlx_cache_restore(second, blocks, 2));
  uint64_t second_uid = 0;
  CHECK_OK(omlx_batch_insert(engine, second, want[7], &second_uid));
  for (size_t i = 8; i < want.size(); ++i) {
    auto events = step(engine);
    CHECK(events.size() == 1);
    CHECK(events[0].uid == second_uid);
    CHECK(events[0].token == want[i]);
    CHECK(events[0].cache_tokens == prompt.size() + i + 1);
  }
  CHECK_OK(omlx_seq_free(second));
  CHECK_OK(omlx_engine_free(engine));
}
```

and add the call as the last line before `std::puts` in `main`:

```cpp
  restored_cache_continues_with_identical_tokens();
```

In `native/engine/tests/CMakeLists.txt`, change the test list line to:

```cmake
foreach(name test_json test_kv_cache test_llama test_engine_parity test_engine_contract)
```

- [ ] **Step 2: Build to verify it fails**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 -k 0`
Expected: FAIL at link time with `undefined reference to 'omlx_cache_extract'`, `'omlx_payload_views'`, `'omlx_payload_release'` and `'omlx_cache_restore'`.

- [ ] **Step 3: Implement extract and restore**

In `native/engine/src/engine.cpp`, add three includes at the top of the include block so it reads:

```cpp
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>
```

Insert after `struct omlx_seq { ... };` (before `namespace {`):

```cpp
struct omlx_payload {
  std::vector<std::vector<uint8_t>> buffers;
  std::vector<std::string> names;
  std::vector<omlx_tensor_view> views;
};
```

Insert before the closing `}  // extern "C"` line, after `omlx_batch_remove`. Restore validates every view before it builds the new cache, copies each view into a `malloc` buffer that the MLX array frees, and assigns the cache only at the end, so a failure leaves the sequence untouched:

```cpp
omlx_status omlx_cache_extract(omlx_seq* seq, uint32_t tok_begin, uint32_t tok_end,
                               omlx_payload** out) {
  return omlx::guard([&] {
    require_detached(seq);
    require(out != nullptr, "out is null");
    uint32_t held = cache_tokens(seq);
    if (tok_end == OMLX_CACHE_END) tok_end = held;
    require(tok_begin < tok_end && tok_end <= held, "token range is outside the cache");
    int begin = static_cast<int>(tok_begin);
    int end = static_cast<int>(tok_end);

    std::vector<mx::array> parts;
    for (const omlx::KVCache& c : seq->state.cache) {
      for (const mx::array* a : {&*c.keys, &*c.values}) {
        parts.push_back(mx::contiguous(
            mx::slice(*a, {0, 0, begin, 0}, {1, a->shape(1), end, a->shape(3)})));
      }
    }
    mx::eval(parts);

    auto payload = std::make_unique<omlx_payload>();
    payload->buffers.reserve(parts.size());
    payload->names.reserve(parts.size());
    for (size_t i = 0; i < parts.size(); ++i) {
      const mx::array& a = parts[i];
      const uint8_t* bytes = a.data<uint8_t>();
      payload->buffers.emplace_back(bytes, bytes + a.nbytes());
      payload->names.push_back("layers." + std::to_string(i / 2) +
                               (i % 2 == 0 ? ".keys" : ".values"));
      omlx_tensor_view view{};
      view.struct_size = sizeof(omlx_tensor_view);
      view.dtype = dtype_code(a.dtype());
      view.ndim = static_cast<uint32_t>(a.ndim());
      for (size_t d = 0; d < a.ndim(); ++d) {
        view.shape[d] = static_cast<uint64_t>(a.shape(static_cast<int>(d)));
      }
      view.data = payload->buffers.back().data();
      view.nbytes = a.nbytes();
      view.name = payload->names.back().c_str();
      payload->views.push_back(view);
    }
    *out = payload.release();
  });
}

omlx_status omlx_payload_views(const omlx_payload* payload, const omlx_tensor_view** views,
                               size_t* n_views) {
  return omlx::guard([&] {
    require(payload != nullptr && views != nullptr && n_views != nullptr, "argument is null");
    *views = payload->views.data();
    *n_views = payload->views.size();
  });
}

void omlx_payload_release(omlx_payload* payload) { delete payload; }

omlx_status omlx_cache_restore(omlx_seq* seq, const omlx_cache_block* blocks, size_t n_blocks) {
  return omlx::guard([&] {
    require_detached(seq);
    require(cache_tokens(seq) == 0, "sequence cache is not empty");
    require(blocks != nullptr && n_blocks > 0, "restore needs at least one block");

    const omlx::LlamaModel& model = seq->engine->model;
    const omlx::LlamaConfig& c = model.config();
    const mx::Dtype dtype = model.dtype();
    const size_t n_tensors = 2 * static_cast<size_t>(c.num_hidden_layers);
    auto corrupt = [](const std::string& what) {
      throw Error(OMLX_E_CACHE_CORRUPT, "cache block " + what);
    };

    std::vector<std::vector<mx::array>> pieces(n_tensors);
    uint64_t total = 0;
    for (size_t b = 0; b < n_blocks; ++b) {
      require_struct(&blocks[b], "omlx_cache_block");
      const omlx_cache_block& block = blocks[b];
      if (block.n_views != n_tensors || block.views == nullptr) {
        corrupt("does not hold two tensors per layer");
      }
      uint64_t tokens = 0;
      for (size_t t = 0; t < n_tensors; ++t) {
        const omlx_tensor_view& v = block.views[t];
        require_struct(&v, "omlx_tensor_view");
        if (t == 0) tokens = v.shape[2];
        if (v.dtype != dtype_code(dtype)) corrupt("has the wrong dtype");
        if (v.ndim != 4 || v.shape[0] != 1 ||
            v.shape[1] != static_cast<uint64_t>(c.num_key_value_heads) ||
            v.shape[3] != static_cast<uint64_t>(c.head_dim)) {
          corrupt("has the wrong shape");
        }
        if (v.shape[2] == 0 || v.shape[2] != tokens) corrupt("has uneven token counts");
        if (v.shape[2] > static_cast<uint64_t>(INT32_MAX) - total) {
          throw Error(OMLX_E_OVERFLOW, "restored cache is too long");
        }
        const uint64_t expected = v.shape[1] * v.shape[2] * v.shape[3] * dtype.size();
        if (v.data == nullptr || v.nbytes != expected) corrupt("has the wrong byte size");

        std::unique_ptr<void, void (*)(void*)> copy(std::malloc(v.nbytes), &std::free);
        if (!copy) throw std::bad_alloc();
        std::memcpy(copy.get(), v.data, v.nbytes);
        pieces[t].push_back(mx::array(
            copy.get(),
            {1, c.num_key_value_heads, static_cast<int>(v.shape[2]), c.head_dim},
            dtype, [](void* p) { std::free(p); }));
        (void)copy.release();
      }
      total += tokens;
    }

    std::vector<omlx::KVCache> cache(static_cast<size_t>(c.num_hidden_layers));
    std::vector<mx::array> state;
    for (size_t l = 0; l < cache.size(); ++l) {
      cache[l].keys = mx::concatenate(pieces[2 * l], 2);
      cache[l].values = mx::concatenate(pieces[2 * l + 1], 2);
      cache[l].offset = static_cast<int>(total);
      state.push_back(*cache[l].keys);
      state.push_back(*cache[l].values);
    }
    mx::eval(state);
    seq->state.cache = std::move(cache);
  });
}
```

- [ ] **Step 4: Build and run the tests**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev -j2 && ctest --test-dir native/engine/build/dev --output-on-failure`
Expected: `100% tests passed, 0 tests failed out of 6`.

- [ ] **Step 5: Run every native test under ASan and UBSan**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && cmake -S native/engine -B native/engine/build/san -G Ninja -DCMAKE_BUILD_TYPE=Debug -DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++ -DOMLX_ENGINE_SANITIZE=ON && ninja -C native/engine/build/san -j2 && ctest --test-dir native/engine/build/san --output-on-failure && ldd native/engine/build/san/tests/test_engine_contract | grep -cE 'libasan|libubsan'`
Expected: `100% tests passed, 0 tests failed out of 6`, then `2` (both sanitizer runtimes are linked). LeakSanitizer runs at exit by default; any report fails the test.

- [ ] **Step 6: Commit**

```bash
git add native/engine/src/engine.cpp native/engine/tests
git commit -m "feat(engine): in-memory cache extract and restore

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 7: omlx-engine-sys

**Model:** sonnet
**Chain:** engine
**Depends on:** 6

**Files:**
- Modify: `native/crates/omlx-engine-sys/Cargo.toml` (add `links`)
- Create: `native/crates/omlx-engine-sys/build.rs`
- Modify: `native/crates/omlx-engine-sys/src/lib.rs` (replace the stub)
- Test: `native/crates/omlx-engine-sys/tests/abi.rs`

**Interfaces:**
- Consumes: `native/engine` (Tasks 2 to 6): the CMake option `OMLX_ENGINE_BUILD_TESTS`, the installed `lib/libomlx_engine.a` and `lib/mlx_library_dir.txt`, every declaration of `omlx_engine.h`.
- Produces (used by Tasks 8 and 9):
  - `build.rs` builds `native/engine` with the `cmake` crate (tests off), links `static=omlx_engine`, `dylib=mlx` and the C++ runtime (`stdc++`, or `c++` on macOS), sets an rpath to the `libmlx` directory for this crate's test binaries, and exports that directory to dependents as `DEP_OMLX_ENGINE_MLX_LIB_DIR` (through `links = "omlx_engine"` and `cargo:mlx_lib_dir=`). MLX is found by CMake through `MLX_ROOT` or `CMAKE_PREFIX_PATH`; both are `rerun-if-env-changed`.
  - `omlx_engine_sys::*`: `OMLX_ENGINE_ABI_VERSION`, `omlx_status` (`i32`) and the status constants, `OMLX_FINISH_*`, `OMLX_DTYPE_*` (`u32`), `OMLX_MAX_DIMS` (`usize`), `OMLX_CACHE_END` (`u32::MAX`), opaque `omlx_engine`, `omlx_seq`, `omlx_payload`, `#[repr(C)]` `Copy` structs `omlx_rt_config`, `omlx_memory_stats`, `omlx_load_params`, `omlx_engine_info`, `omlx_seq_params`, `omlx_prefill_result`, `omlx_token_event`, `omlx_tensor_view`, `omlx_cache_block` with the header's field names, and every function of the header in an `unsafe extern "C"` block.

- [ ] **Step 1: Write the failing test**

Create `native/crates/omlx-engine-sys/tests/abi.rs`. The layout test pins LP64 sizes and offsets of every struct, so a field added on one side only fails here:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Checks that the declarations agree with the linked C library.

use std::ffi::{CStr, CString};
use std::mem::{offset_of, size_of};
use std::ptr;
use std::thread;

use omlx_engine_sys as sys;

const MODEL_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/engine/model"
);

fn last_error() -> String {
    unsafe { CStr::from_ptr(sys::omlx_last_error()) }
        .to_string_lossy()
        .into_owned()
}

fn load() -> *mut sys::omlx_engine {
    let model_dir = CString::new(MODEL_DIR).unwrap();
    let params = sys::omlx_load_params {
        struct_size: size_of::<sys::omlx_load_params>() as u32,
        reserved: 0,
        model_dir: model_dir.as_ptr(),
    };
    let mut engine = ptr::null_mut();
    let status = unsafe { sys::omlx_engine_load(&params, &mut engine) };
    assert_eq!(status, sys::OMLX_OK, "{}", last_error());
    engine
}

fn empty_info() -> sys::omlx_engine_info {
    sys::omlx_engine_info {
        struct_size: size_of::<sys::omlx_engine_info>() as u32,
        vocab_size: 0,
        num_layers: 0,
        hidden_size: 0,
        num_kv_heads: 0,
        head_dim: 0,
        kv_dtype: 0,
        reserved: 0,
        kv_bytes_per_token: 0,
    }
}

#[test]
fn abi_version_matches_the_header() {
    assert_eq!(
        unsafe { sys::omlx_abi_version() },
        sys::OMLX_ENGINE_ABI_VERSION
    );
    assert_eq!(sys::OMLX_ENGINE_ABI_VERSION, 0);
}

#[test]
fn struct_layouts_match_the_lp64_c_layout() {
    assert_eq!(size_of::<sys::omlx_rt_config>(), 24);
    assert_eq!(size_of::<sys::omlx_memory_stats>(), 32);
    assert_eq!(size_of::<sys::omlx_load_params>(), 16);
    assert_eq!(size_of::<sys::omlx_engine_info>(), 40);
    assert_eq!(size_of::<sys::omlx_seq_params>(), 40);
    assert_eq!(size_of::<sys::omlx_prefill_result>(), 8);
    assert_eq!(size_of::<sys::omlx_token_event>(), 32);
    assert_eq!(size_of::<sys::omlx_tensor_view>(), 104);
    assert_eq!(size_of::<sys::omlx_cache_block>(), 24);
    assert_eq!(offset_of!(sys::omlx_engine_info, kv_bytes_per_token), 32);
    assert_eq!(offset_of!(sys::omlx_seq_params, stop_tokens), 24);
    assert_eq!(offset_of!(sys::omlx_token_event, logprobs), 24);
    assert_eq!(offset_of!(sys::omlx_tensor_view, data), 80);
    assert_eq!(offset_of!(sys::omlx_tensor_view, name), 96);
}

#[test]
fn a_struct_size_that_is_too_small_is_invalid() {
    let mut stats = sys::omlx_memory_stats {
        struct_size: 8,
        reserved: 0,
        active_bytes: 0,
        cache_bytes: 0,
        peak_bytes: 0,
    };
    assert_eq!(
        unsafe { sys::omlx_rt_memory(&mut stats) },
        sys::OMLX_E_INVALID
    );
    assert_eq!(
        last_error(),
        "omlx_memory_stats has a struct_size that is too small"
    );
}

#[test]
fn load_describe_and_free_round_trip() {
    let engine = load();
    let mut info = empty_info();
    assert_eq!(
        unsafe { sys::omlx_engine_describe(engine, &mut info) },
        sys::OMLX_OK
    );
    assert_eq!(
        (
            info.vocab_size,
            info.num_layers,
            info.hidden_size,
            info.num_kv_heads,
            info.head_dim
        ),
        (64, 2, 32, 2, 8)
    );
    assert_eq!(info.kv_dtype, sys::OMLX_DTYPE_FLOAT32);
    assert_eq!(info.kv_bytes_per_token, 256);
    assert_eq!(last_error(), "");
    assert_eq!(unsafe { sys::omlx_engine_free(engine) }, sys::OMLX_OK);
}

#[test]
fn a_call_from_a_foreign_thread_is_wrong_thread() {
    let engine = load();
    let address = engine as usize;
    let foreign = thread::spawn(move || {
        let engine = address as *mut sys::omlx_engine;
        let mut info = empty_info();
        let describe = unsafe { sys::omlx_engine_describe(engine, &mut info) };
        let message = last_error();
        let free = unsafe { sys::omlx_engine_free(engine) };
        (describe, message, free)
    })
    .join()
    .unwrap();
    assert_eq!(
        foreign,
        (
            sys::OMLX_E_WRONG_THREAD,
            "called from a thread that is not the engine thread".to_owned(),
            sys::OMLX_E_WRONG_THREAD
        )
    );
    assert_eq!(unsafe { sys::omlx_engine_free(engine) }, sys::OMLX_OK);
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine-sys`
Expected: FAIL to compile, `error[E0425]: cannot find function 'omlx_abi_version' in crate 'sys'` and `error[E0422]: cannot find struct, variant or union type 'omlx_engine_info' in crate 'sys'` among 41 errors.

- [ ] **Step 3: Write the manifest and the build script**

Replace `native/crates/omlx-engine-sys/Cargo.toml` with:

```toml
# SPDX-License-Identifier: Apache-2.0
[package]
name = "omlx-engine-sys"
description = "Raw bindings to omlx_engine.h."
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
repository.workspace = true
publish.workspace = true
links = "omlx_engine"

[dependencies]
libc.workspace = true

[build-dependencies]
cmake.workspace = true
```

Create `native/crates/omlx-engine-sys/build.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Builds `native/engine` with CMake and links it together with MLX.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let engine_dir = manifest_dir.join("../../engine");
    for path in ["CMakeLists.txt", "include", "src"] {
        println!("cargo:rerun-if-changed={}", engine_dir.join(path).display());
    }
    println!("cargo:rerun-if-env-changed=MLX_ROOT");
    println!("cargo:rerun-if-env-changed=CMAKE_PREFIX_PATH");

    let install_dir = cmake::Config::new(&engine_dir)
        .define("OMLX_ENGINE_BUILD_TESTS", "OFF")
        .build();
    let lib_dir = install_dir.join("lib");
    let mlx_lib_dir = fs::read_to_string(lib_dir.join("mlx_library_dir.txt"))
        .expect("the engine build records where libmlx lives");
    let mlx_lib_dir = mlx_lib_dir.trim();

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=omlx_engine");
    println!("cargo:rustc-link-search=native={mlx_lib_dir}");
    println!("cargo:rustc-link-lib=dylib=mlx");
    let cxx_runtime = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        "c++"
    } else {
        "stdc++"
    };
    println!("cargo:rustc-link-lib=dylib={cxx_runtime}");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{mlx_lib_dir}");
    println!("cargo:mlx_lib_dir={mlx_lib_dir}");
}
```

- [ ] **Step 4: Write the declarations**

Replace `native/crates/omlx-engine-sys/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Raw bindings to omlx_engine.h.
//!
//! The declarations mirror `native/engine/include/omlx_engine.h` field for
//! field. The build script exports the directory of `libmlx` to dependent
//! build scripts as `DEP_OMLX_ENGINE_MLX_LIB_DIR`.

#![allow(non_camel_case_types)]

use libc::{c_char, c_void, size_t};

pub const OMLX_ENGINE_ABI_VERSION: u32 = 0;

pub type omlx_status = i32;
pub const OMLX_OK: omlx_status = 0;
pub const OMLX_UNSUPPORTED: omlx_status = 1;
pub const OMLX_E_OOM: omlx_status = 2;
pub const OMLX_E_CACHE_CORRUPT: omlx_status = 3;
pub const OMLX_E_OVERFLOW: omlx_status = 4;
pub const OMLX_E_INVALID: omlx_status = 5;
pub const OMLX_E_WRONG_THREAD: omlx_status = 6;
pub const OMLX_E_INTERNAL: omlx_status = -1;

pub const OMLX_FINISH_NONE: u32 = 0;
pub const OMLX_FINISH_STOP: u32 = 1;
pub const OMLX_FINISH_LENGTH: u32 = 2;

pub const OMLX_DTYPE_FLOAT16: u32 = 1;
pub const OMLX_DTYPE_BFLOAT16: u32 = 2;
pub const OMLX_DTYPE_FLOAT32: u32 = 3;

pub const OMLX_MAX_DIMS: usize = 8;
pub const OMLX_CACHE_END: u32 = u32::MAX;

#[repr(C)]
pub struct omlx_engine {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct omlx_seq {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct omlx_payload {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_rt_config {
    pub struct_size: u32,
    pub reserved: u32,
    pub memory_limit_bytes: u64,
    pub cache_limit_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_memory_stats {
    pub struct_size: u32,
    pub reserved: u32,
    pub active_bytes: u64,
    pub cache_bytes: u64,
    pub peak_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_load_params {
    pub struct_size: u32,
    pub reserved: u32,
    pub model_dir: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_engine_info {
    pub struct_size: u32,
    pub vocab_size: u32,
    pub num_layers: u32,
    pub hidden_size: u32,
    pub num_kv_heads: u32,
    pub head_dim: u32,
    pub kv_dtype: u32,
    pub reserved: u32,
    pub kv_bytes_per_token: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_seq_params {
    pub struct_size: u32,
    pub max_tokens: u32,
    pub temperature: f32,
    pub reserved: u32,
    pub seed: u64,
    pub stop_tokens: *const u32,
    pub n_stop_tokens: size_t,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_prefill_result {
    pub struct_size: u32,
    pub cache_tokens: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_token_event {
    pub struct_size: u32,
    pub token: u32,
    pub uid: u64,
    pub finish: u32,
    pub cache_tokens: u32,
    pub logprobs: *const f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_tensor_view {
    pub struct_size: u32,
    pub dtype: u32,
    pub ndim: u32,
    pub reserved: u32,
    pub shape: [u64; OMLX_MAX_DIMS],
    pub data: *const c_void,
    pub nbytes: size_t,
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_cache_block {
    pub struct_size: u32,
    pub reserved: u32,
    pub views: *const omlx_tensor_view,
    pub n_views: size_t,
}

unsafe extern "C" {
    pub fn omlx_abi_version() -> u32;
    pub fn omlx_last_error() -> *const c_char;
    pub fn omlx_rt_init(cfg: *const omlx_rt_config) -> omlx_status;
    pub fn omlx_rt_memory(out: *mut omlx_memory_stats) -> omlx_status;

    pub fn omlx_engine_load(
        params: *const omlx_load_params,
        out: *mut *mut omlx_engine,
    ) -> omlx_status;
    pub fn omlx_engine_describe(
        engine: *const omlx_engine,
        out: *mut omlx_engine_info,
    ) -> omlx_status;
    pub fn omlx_engine_free(engine: *mut omlx_engine) -> omlx_status;

    pub fn omlx_seq_new(
        engine: *mut omlx_engine,
        params: *const omlx_seq_params,
        out: *mut *mut omlx_seq,
    ) -> omlx_status;
    pub fn omlx_seq_free(seq: *mut omlx_seq) -> omlx_status;

    pub fn omlx_prefill(
        seq: *mut omlx_seq,
        tokens: *const u32,
        n_tokens: size_t,
        out: *mut omlx_prefill_result,
    ) -> omlx_status;
    pub fn omlx_batch_insert(
        engine: *mut omlx_engine,
        seq: *mut omlx_seq,
        last_token: u32,
        uid_out: *mut u64,
    ) -> omlx_status;
    pub fn omlx_decode_step(
        engine: *mut omlx_engine,
        out: *mut omlx_token_event,
        cap: size_t,
        n_out: *mut size_t,
    ) -> omlx_status;
    pub fn omlx_batch_remove(
        engine: *mut omlx_engine,
        uid: u64,
        detached_out: *mut *mut omlx_seq,
    ) -> omlx_status;

    pub fn omlx_cache_extract(
        seq: *mut omlx_seq,
        tok_begin: u32,
        tok_end: u32,
        out: *mut *mut omlx_payload,
    ) -> omlx_status;
    pub fn omlx_payload_views(
        payload: *const omlx_payload,
        views: *mut *const omlx_tensor_view,
        n_views: *mut size_t,
    ) -> omlx_status;
    pub fn omlx_payload_release(payload: *mut omlx_payload);
    pub fn omlx_cache_restore(
        seq: *mut omlx_seq,
        blocks: *const omlx_cache_block,
        n_blocks: size_t,
    ) -> omlx_status;
}
```

- [ ] **Step 5: Run the tests and the linters**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine-sys && cargo fmt -p omlx-engine-sys --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-engine-sys --all-targets -- -D warnings`
Expected: `tests/abi.rs` reports `test result: ok. 5 passed`; no fmt output; clippy `Finished` with no warnings. `git status --short native/Cargo.lock` prints nothing.

- [ ] **Step 6: Commit**

```bash
git add native/crates/omlx-engine-sys
git commit -m "feat(omlx-engine-sys): raw bindings and CMake build of the native engine

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 8: omlx-engine safe wrapper

**Model:** sonnet
**Chain:** engine
**Depends on:** 7

**Files:**
- Create: `native/crates/omlx-engine/build.rs`
- Modify: `native/crates/omlx-engine/src/lib.rs` (replace the stub)
- Create: `native/crates/omlx-engine/src/engine.rs`, `native/crates/omlx-engine/src/payload.rs`
- Test: `native/crates/omlx-engine/tests/common/mod.rs`, `native/crates/omlx-engine/tests/engine.rs`

**Interfaces:**
- Consumes (Task 7): `omlx_engine_sys` constants, structs and functions; the build-script metadata `DEP_OMLX_ENGINE_MLX_LIB_DIR`. Task 1 goldens `model/`, `greedy.jsonl`, `sampled.jsonl`, `batch.jsonl`. The manifest `native/crates/omlx-engine/Cargo.toml` stays as it is at the base commit (deps `omlx-engine-sys`, `serde`, `serde_json`, `thiserror`; dev-dep `tempfile`).
- Produces (used by Task 9 and by later tracks):
  - `pub enum Error { Unsupported(String), OutOfMemory(String), CacheCorrupt(String), Overflow(String), Invalid(String), WrongThread(String), Internal(String) }` (`thiserror`, `Clone + PartialEq + Eq + Send`), carrying the `omlx_last_error` message; `pub(crate) fn check(sys::omlx_status) -> Result<(), Error>`; `pub(crate) fn struct_size<T>() -> u32`.
  - `pub fn abi_version() -> u32`; `pub struct RuntimeConfig { pub memory_limit_bytes: u64, pub cache_limit_bytes: u64 }` (`Default`); `pub fn init_runtime(RuntimeConfig) -> Result<(), Error>`; `pub struct MemoryStats { pub active_bytes, pub cache_bytes, pub peak_bytes: u64 }`; `pub fn memory_stats() -> Result<MemoryStats, Error>`.
  - `pub enum Dtype { Float16, BFloat16, Float32 }` in `src/payload.rs` with `pub(crate) fn from_code(u32) -> Option<Dtype>` (Task 9 adds `code()`, `Payload` and `TensorView` to this file).
  - `pub struct EngineInfo { vocab_size, num_layers, hidden_size, num_kv_heads, head_dim: u32, kv_dtype: Dtype, kv_bytes_per_token: u64 }`; `pub struct SeqParams { pub max_tokens: u32, pub temperature: f32, pub seed: u64, pub stop_tokens: Vec<u32> }`; `pub enum Finish { Stop, Length }`; `pub struct TokenEvent<'a> { pub uid: u64, pub token: u32, pub finish: Option<Finish>, pub cache_tokens: u32, pub logprobs: &'a [f32] }`.
  - `pub struct Engine` (`!Send`, owns an `Rc<Handle>` that frees the C engine when the last owner drops): `load(&Path) -> Result<Engine, Error>`, `info(&self) -> EngineInfo`, `batch_len(&self) -> usize`, `new_sequence(&self, &SeqParams) -> Result<Sequence, Error>`, `insert(&mut self, Sequence, last_token: u32) -> Result<u64, Error>` (the engine owns the sequence while it decodes; on failure the sequence is dropped), `decode_step(&mut self) -> Result<Vec<TokenEvent<'_>>, Error>`, `remove(&mut self, uid: u64) -> Result<Sequence, Error>` (hands back a decoding or finished row; `Error::Invalid("uid is not held by this engine")` otherwise). Dropping the engine detaches decoding rows first.
  - `pub struct Sequence` (`!Send`, holds a clone of the engine's `Rc<Handle>`; its fields are `raw: NonNull<sys::omlx_seq>` and `_engine: Rc<Handle>`): `prefill(&mut self, &[u32]) -> Result<u32, Error>`.
  - Test helpers in `tests/common/mod.rs`: `golden(&str) -> PathBuf`, `records(&str) -> Vec<Value>`, `tokens(&Value) -> Vec<u32>`, `greedy(u32) -> SeqParams`, `start(&mut Engine, Sequence, &[u32]) -> u64`, `step_one(&mut Engine) -> (u64, u32, Option<Finish>, u32)`.

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-engine/tests/common/mod.rs`:

```rust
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
```

Create `native/crates/omlx-engine/tests/engine.rs`. `two_engine_threads_decode_at_the_same_time` covers Review Focus item 4 and `dropping_the_engine_releases_rows_that_are_still_decoding` item 5:

```rust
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
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine`
Expected: FAIL to compile, `error[E0432]: unresolved imports 'omlx_engine::Dtype', 'omlx_engine::Engine', ...` and `error[E0425]: cannot find function 'abi_version' in crate 'omlx_engine'`.

- [ ] **Step 3: Write the build script**

Create `native/crates/omlx-engine/build.rs` (the test binaries of this crate need the rpath to `libmlx` too; `rustc-link-arg` from the sys crate only reaches that crate's own binaries):

```rust
// SPDX-License-Identifier: Apache-2.0
//! Points the test binaries of this crate at the directory that holds `libmlx`.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mlx_lib_dir = env::var("DEP_OMLX_ENGINE_MLX_LIB_DIR")
        .expect("omlx-engine-sys exports the libmlx directory");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{mlx_lib_dir}");
}
```

- [ ] **Step 4: Write the crate root and the dtype**

Replace `native/crates/omlx-engine/src/lib.rs` with the following. The two `const _` blocks are compile-time checks: the first stops compiling if `Engine` or `Sequence` ever becomes `Send`, the second if `Error` stops being `Send`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Safe wrapper over the native MLX engine.
//!
//! An [`Engine`] and its [`Sequence`]s belong to the thread that loaded the
//! engine. Both are `!Send`, so safe code cannot make the call that the C
//! library answers with `OMLX_E_WRONG_THREAD`.

mod engine;
mod payload;

use std::ffi::CStr;

use omlx_engine_sys as sys;

pub use engine::{Engine, EngineInfo, Finish, SeqParams, Sequence, TokenEvent};
pub use payload::Dtype;

/// A failed engine call: the status of `omlx_engine.h` with the message of `omlx_last_error`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("out of memory: {0}")]
    OutOfMemory(String),
    #[error("cache corrupt: {0}")]
    CacheCorrupt(String),
    #[error("overflow: {0}")]
    Overflow(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("wrong thread: {0}")]
    WrongThread(String),
    #[error("internal: {0}")]
    Internal(String),
}

/// Limits for the MLX allocator. A zero keeps the current limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeConfig {
    pub memory_limit_bytes: u64,
    pub cache_limit_bytes: u64,
}

/// Allocator counters of the MLX runtime in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStats {
    pub active_bytes: u64,
    pub cache_bytes: u64,
    pub peak_bytes: u64,
}

/// ABI version of the linked engine library.
pub fn abi_version() -> u32 {
    // SAFETY: the function takes no arguments and reads a constant.
    unsafe { sys::omlx_abi_version() }
}

/// Applies allocator limits to the MLX runtime.
pub fn init_runtime(config: RuntimeConfig) -> Result<(), Error> {
    let raw = sys::omlx_rt_config {
        struct_size: struct_size::<sys::omlx_rt_config>(),
        reserved: 0,
        memory_limit_bytes: config.memory_limit_bytes,
        cache_limit_bytes: config.cache_limit_bytes,
    };
    // SAFETY: raw is a valid omlx_rt_config for the duration of the call.
    check(unsafe { sys::omlx_rt_init(&raw) })
}

/// Reads the allocator counters of the MLX runtime.
pub fn memory_stats() -> Result<MemoryStats, Error> {
    let mut raw = sys::omlx_memory_stats {
        struct_size: struct_size::<sys::omlx_memory_stats>(),
        reserved: 0,
        active_bytes: 0,
        cache_bytes: 0,
        peak_bytes: 0,
    };
    // SAFETY: raw is a valid omlx_memory_stats that the call fills in.
    check(unsafe { sys::omlx_rt_memory(&mut raw) })?;
    Ok(MemoryStats {
        active_bytes: raw.active_bytes,
        cache_bytes: raw.cache_bytes,
        peak_bytes: raw.peak_bytes,
    })
}

pub(crate) fn struct_size<T>() -> u32 {
    size_of::<T>() as u32
}

pub(crate) fn check(status: sys::omlx_status) -> Result<(), Error> {
    if status == sys::OMLX_OK {
        return Ok(());
    }
    // SAFETY: omlx_last_error returns a NUL-terminated string that this thread owns
    // until its next engine call.
    let message = unsafe { CStr::from_ptr(sys::omlx_last_error()) }
        .to_string_lossy()
        .into_owned();
    Err(match status {
        sys::OMLX_UNSUPPORTED => Error::Unsupported(message),
        sys::OMLX_E_OOM => Error::OutOfMemory(message),
        sys::OMLX_E_CACHE_CORRUPT => Error::CacheCorrupt(message),
        sys::OMLX_E_OVERFLOW => Error::Overflow(message),
        sys::OMLX_E_INVALID => Error::Invalid(message),
        sys::OMLX_E_WRONG_THREAD => Error::WrongThread(message),
        _ => Error::Internal(message),
    })
}

trait AmbiguousIfSend<A> {
    fn probe() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

// Fails to compile if a handle becomes Send: the probe would then have two candidates.
const _: fn() = || {
    let _ = <Engine as AmbiguousIfSend<_>>::probe;
    let _ = <Sequence as AmbiguousIfSend<_>>::probe;
};

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<Error>();
};
```

Create `native/crates/omlx-engine/src/payload.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_engine_sys as sys;

/// Element type of a cache tensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dtype {
    Float16,
    BFloat16,
    Float32,
}

impl Dtype {
    pub(crate) fn from_code(code: u32) -> Option<Dtype> {
        match code {
            sys::OMLX_DTYPE_FLOAT16 => Some(Dtype::Float16),
            sys::OMLX_DTYPE_BFLOAT16 => Some(Dtype::BFloat16),
            sys::OMLX_DTYPE_FLOAT32 => Some(Dtype::Float32),
            _ => None,
        }
    }
}
```

- [ ] **Step 5: Write the engine and sequence handles**

Create `native/crates/omlx-engine/src/engine.rs`. `decode_step` sizes the event buffer from the rows still decoding, and the returned `logprobs` slices borrow `&mut self`, so they cannot outlive the next call that changes the engine:

```rust
// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::CString;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::slice;

use omlx_engine_sys as sys;

use crate::payload::Dtype;
use crate::{Error, check, struct_size};

/// Shape of the loaded model as the cache store needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineInfo {
    pub vocab_size: u32,
    pub num_layers: u32,
    pub hidden_size: u32,
    pub num_kv_heads: u32,
    pub head_dim: u32,
    pub kv_dtype: Dtype,
    pub kv_bytes_per_token: u64,
}

/// Sampling and stopping parameters of one sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct SeqParams {
    /// The row finishes with [`Finish::Length`] at this count. Must be greater than 0.
    pub max_tokens: u32,
    /// 0 selects argmax.
    pub temperature: f32,
    /// Starts the key chain of the row when `temperature` is greater than 0.
    pub seed: u64,
    /// The row finishes with [`Finish::Stop`] on any of these tokens.
    pub stop_tokens: Vec<u32>,
}

/// Why a row left the decode batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Stop,
    Length,
}

/// One token of one row. `logprobs` borrows engine memory, so the events of a
/// step must be dropped before the next call that changes the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenEvent<'a> {
    pub uid: u64,
    pub token: u32,
    pub finish: Option<Finish>,
    /// Tokens held by the cache of the row, this token included.
    pub cache_tokens: u32,
    pub logprobs: &'a [f32],
}

struct Handle {
    raw: NonNull<sys::omlx_engine>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: every sequence holds an Rc of this handle, so none is alive here,
        // and Rc keeps the drop on the engine thread.
        unsafe { sys::omlx_engine_free(self.raw.as_ptr()) };
    }
}

struct Row {
    sequence: Sequence,
    decoding: bool,
}

/// A loaded model with its decode batch. Lives on the thread that loaded it.
pub struct Engine {
    rows: HashMap<u64, Row>,
    events: Vec<sys::omlx_token_event>,
    info: EngineInfo,
    handle: Rc<Handle>,
}

impl Engine {
    /// Loads `config.json` and `model*.safetensors` from `model_dir`. The
    /// calling thread becomes the engine thread.
    pub fn load(model_dir: &Path) -> Result<Engine, Error> {
        let dir = CString::new(model_dir.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::Invalid("model_dir contains a NUL byte".to_owned()))?;
        let params = sys::omlx_load_params {
            struct_size: struct_size::<sys::omlx_load_params>(),
            reserved: 0,
            model_dir: dir.as_ptr(),
        };
        let mut raw = ptr::null_mut();
        // SAFETY: params and the out pointer are valid for the call.
        check(unsafe { sys::omlx_engine_load(&params, &mut raw) })?;
        let raw =
            NonNull::new(raw).ok_or_else(|| Error::Internal("engine handle is null".to_owned()))?;
        let handle = Rc::new(Handle { raw });

        let mut described = sys::omlx_engine_info {
            struct_size: struct_size::<sys::omlx_engine_info>(),
            vocab_size: 0,
            num_layers: 0,
            hidden_size: 0,
            num_kv_heads: 0,
            head_dim: 0,
            kv_dtype: 0,
            reserved: 0,
            kv_bytes_per_token: 0,
        };
        // SAFETY: the handle is alive and described is a valid out struct.
        check(unsafe { sys::omlx_engine_describe(handle.raw.as_ptr(), &mut described) })?;
        let kv_dtype = Dtype::from_code(described.kv_dtype)
            .ok_or_else(|| Error::Internal("engine reported an unknown dtype".to_owned()))?;
        Ok(Engine {
            rows: HashMap::new(),
            events: Vec::new(),
            info: EngineInfo {
                vocab_size: described.vocab_size,
                num_layers: described.num_layers,
                hidden_size: described.hidden_size,
                num_kv_heads: described.num_kv_heads,
                head_dim: described.head_dim,
                kv_dtype,
                kv_bytes_per_token: described.kv_bytes_per_token,
            },
            handle,
        })
    }

    pub fn info(&self) -> EngineInfo {
        self.info
    }

    /// Number of rows that the next [`Engine::decode_step`] advances.
    pub fn batch_len(&self) -> usize {
        self.rows.values().filter(|row| row.decoding).count()
    }

    /// Creates a detached sequence with an empty cache.
    pub fn new_sequence(&self, params: &SeqParams) -> Result<Sequence, Error> {
        let raw_params = sys::omlx_seq_params {
            struct_size: struct_size::<sys::omlx_seq_params>(),
            max_tokens: params.max_tokens,
            temperature: params.temperature,
            reserved: 0,
            seed: params.seed,
            stop_tokens: params.stop_tokens.as_ptr(),
            n_stop_tokens: params.stop_tokens.len(),
        };
        let mut raw = ptr::null_mut();
        // SAFETY: the handle is alive; the engine copies the stop tokens before returning.
        check(unsafe { sys::omlx_seq_new(self.handle.raw.as_ptr(), &raw_params, &mut raw) })?;
        let raw = NonNull::new(raw)
            .ok_or_else(|| Error::Internal("sequence handle is null".to_owned()))?;
        Ok(Sequence {
            raw,
            _engine: Rc::clone(&self.handle),
        })
    }

    /// Moves the sequence into the decode batch and returns its uid. The engine
    /// runs `last_token` and samples the first output token, which the next
    /// [`Engine::decode_step`] returns. On failure the sequence is dropped.
    pub fn insert(&mut self, sequence: Sequence, last_token: u32) -> Result<u64, Error> {
        let mut uid = 0u64;
        // SAFETY: both handles are alive and the out pointer is valid.
        check(unsafe {
            sys::omlx_batch_insert(
                self.handle.raw.as_ptr(),
                sequence.raw.as_ptr(),
                last_token,
                &mut uid,
            )
        })?;
        self.rows.insert(
            uid,
            Row {
                sequence,
                decoding: true,
            },
        );
        Ok(uid)
    }

    /// One decode step for every row. A row whose event carries a finish
    /// reason has left the batch; [`Engine::remove`] hands its sequence back.
    pub fn decode_step(&mut self) -> Result<Vec<TokenEvent<'_>>, Error> {
        let cap = self.batch_len();
        self.events.clear();
        self.events.resize(
            cap,
            sys::omlx_token_event {
                struct_size: struct_size::<sys::omlx_token_event>(),
                token: 0,
                uid: 0,
                finish: sys::OMLX_FINISH_NONE,
                cache_tokens: 0,
                logprobs: ptr::null(),
            },
        );
        let mut n_events = 0usize;
        // SAFETY: the buffer holds cap events and the out pointer is valid.
        check(unsafe {
            sys::omlx_decode_step(
                self.handle.raw.as_ptr(),
                self.events.as_mut_ptr(),
                cap,
                &mut n_events,
            )
        })?;
        self.events.truncate(n_events);

        let vocab = self.info.vocab_size as usize;
        let mut out = Vec::with_capacity(n_events);
        for event in &self.events {
            let finish = match event.finish {
                sys::OMLX_FINISH_NONE => None,
                sys::OMLX_FINISH_STOP => Some(Finish::Stop),
                sys::OMLX_FINISH_LENGTH => Some(Finish::Length),
                _ => {
                    return Err(Error::Internal(
                        "engine reported an unknown finish reason".to_owned(),
                    ));
                }
            };
            if finish.is_some()
                && let Some(row) = self.rows.get_mut(&event.uid)
            {
                row.decoding = false;
            }
            // SAFETY: the engine keeps vocab_size floats alive until the next decode
            // step, and that call needs the &mut self that the result borrows.
            let logprobs = unsafe { slice::from_raw_parts(event.logprobs, vocab) };
            out.push(TokenEvent {
                uid: event.uid,
                token: event.token,
                finish,
                cache_tokens: event.cache_tokens,
                logprobs,
            });
        }
        Ok(out)
    }

    /// Hands back the sequence of `uid` with its cache. A row that is still
    /// decoding is taken out of the batch first.
    pub fn remove(&mut self, uid: u64) -> Result<Sequence, Error> {
        match self.rows.entry(uid) {
            Entry::Vacant(_) => Err(Error::Invalid("uid is not held by this engine".to_owned())),
            Entry::Occupied(entry) => {
                if entry.get().decoding {
                    let mut detached = ptr::null_mut();
                    // SAFETY: the handle is alive and the out pointer is valid.
                    check(unsafe {
                        sys::omlx_batch_remove(self.handle.raw.as_ptr(), uid, &mut detached)
                    })?;
                }
                Ok(entry.remove().sequence)
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for (uid, row) in &self.rows {
            if row.decoding {
                let mut detached = ptr::null_mut();
                // SAFETY: the handle is alive; a row must leave the batch before its
                // sequence can be freed.
                unsafe { sys::omlx_batch_remove(self.handle.raw.as_ptr(), *uid, &mut detached) };
            }
        }
    }
}

/// One conversation's cache and sampling state. Lives on the engine thread.
pub struct Sequence {
    raw: NonNull<sys::omlx_seq>,
    _engine: Rc<Handle>,
}

impl Sequence {
    /// Runs `tokens` through the model, appends them to the cache and returns
    /// the number of tokens the cache holds.
    pub fn prefill(&mut self, tokens: &[u32]) -> Result<u32, Error> {
        let mut result = sys::omlx_prefill_result {
            struct_size: struct_size::<sys::omlx_prefill_result>(),
            cache_tokens: 0,
        };
        // SAFETY: the sequence is alive and detached; tokens is valid for its length.
        check(unsafe {
            sys::omlx_prefill(
                self.raw.as_ptr(),
                tokens.as_ptr(),
                tokens.len(),
                &mut result,
            )
        })?;
        Ok(result.cache_tokens)
    }
}

impl Drop for Sequence {
    fn drop(&mut self) {
        // SAFETY: a sequence owned by safe code is detached: Engine::insert takes
        // ownership and Engine::drop detaches its rows first.
        unsafe { sys::omlx_seq_free(self.raw.as_ptr()) };
    }
}
```

- [ ] **Step 6: Run the tests and the linters**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine && cargo fmt -p omlx-engine --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-engine --all-targets -- -D warnings`
Expected: `tests/engine.rs` reports `test result: ok. 8 passed`; no fmt output; clippy `Finished` with no warnings.

- [ ] **Step 7: Commit**

```bash
git add native/crates/omlx-engine
git commit -m "feat(omlx-engine): safe engine and sequence handles over omlx_engine.h

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 9: omlx-engine payloads

**Model:** sonnet
**Chain:** engine
**Depends on:** 8

**Files:**
- Modify: `native/crates/omlx-engine/src/lib.rs` (exports, `CACHE_END`, `Payload` send check)
- Modify: `native/crates/omlx-engine/src/payload.rs` (`Dtype::code`, `TensorView`, `Payload`)
- Modify: `native/crates/omlx-engine/src/engine.rs` (imports, `Sequence::extract`, `Sequence::restore`)
- Test: `native/crates/omlx-engine/tests/payload.rs`

**Interfaces:**
- Consumes: Task 8 `Engine`, `Sequence` (fields `raw: NonNull<sys::omlx_seq>`, `_engine`), `Dtype::from_code`, `check`, `struct_size`, `Error`, and the helpers of `tests/common/mod.rs` (`golden`, `greedy`, `records`, `start`, `step_one`, `tokens`); Task 7 `omlx_cache_extract`, `omlx_payload_views`, `omlx_payload_release`, `omlx_cache_restore`, `omlx_tensor_view`, `omlx_cache_block`, `OMLX_MAX_DIMS`, `OMLX_CACHE_END`.
- Produces:
  - `pub const CACHE_END: u32` (= `OMLX_CACHE_END`).
  - `pub struct TensorView<'a> { pub name: &'a str, pub dtype: Dtype, pub shape: Vec<u64>, pub data: &'a [u8] }`.
  - `pub struct Payload` (`Send`, releases the C payload on drop): `tensors(&self) -> Result<Vec<TensorView<'_>>, Error>` (keys then values per layer).
  - `Sequence::extract(&self, tokens: Range<u32>) -> Result<Payload, Error>`; `Sequence::restore(&mut self, blocks: &[&[TensorView<'_>]]) -> Result<(), Error>` (a shape with more than 8 dimensions is `Error::CacheCorrupt("cache block has too many dimensions")` before any C call; names are not read).

- [ ] **Step 1: Write the failing test**

Create `native/crates/omlx-engine/tests/payload.rs`. `extract_then_restore_continues_with_identical_tokens` is the E9 restore criterion through safe Rust; `a_payload_moves_to_another_thread_and_outlives_the_engine` covers Review Focus item 5:

```rust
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
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine --test payload`
Expected: FAIL to compile, `error[E0432]: unresolved imports 'omlx_engine::CACHE_END', 'omlx_engine::TensorView'` and `error[E0599]: no method named 'extract' found` / `no method named 'restore' found`.

- [ ] **Step 3: Write the payload types**

Replace `native/crates/omlx-engine/src/payload.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
use std::ffi::CStr;
use std::ptr::{self, NonNull};
use std::slice;

use omlx_engine_sys as sys;

use crate::{Error, check};

/// Element type of a cache tensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dtype {
    Float16,
    BFloat16,
    Float32,
}

impl Dtype {
    pub(crate) fn from_code(code: u32) -> Option<Dtype> {
        match code {
            sys::OMLX_DTYPE_FLOAT16 => Some(Dtype::Float16),
            sys::OMLX_DTYPE_BFLOAT16 => Some(Dtype::BFloat16),
            sys::OMLX_DTYPE_FLOAT32 => Some(Dtype::Float32),
            _ => None,
        }
    }

    pub(crate) fn code(self) -> u32 {
        match self {
            Dtype::Float16 => sys::OMLX_DTYPE_FLOAT16,
            Dtype::BFloat16 => sys::OMLX_DTYPE_BFLOAT16,
            Dtype::Float32 => sys::OMLX_DTYPE_FLOAT32,
        }
    }
}

/// One cache tensor in host memory: `layers.<i>.keys` or `layers.<i>.values`,
/// shape `[1, kv_heads, tokens, head_dim]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorView<'a> {
    pub name: &'a str,
    pub dtype: Dtype,
    pub shape: Vec<u64>,
    pub data: &'a [u8],
}

/// Host copy of a token range of a sequence cache.
#[derive(Debug)]
pub struct Payload {
    raw: NonNull<sys::omlx_payload>,
}

// SAFETY: a payload owns plain host buffers and the C functions that take one run on any thread.
unsafe impl Send for Payload {}

impl Payload {
    pub(crate) fn from_raw(raw: NonNull<sys::omlx_payload>) -> Payload {
        Payload { raw }
    }

    /// The tensors of the payload: keys then values for each layer.
    pub fn tensors(&self) -> Result<Vec<TensorView<'_>>, Error> {
        let mut views = ptr::null();
        let mut n_views = 0usize;
        // SAFETY: the payload is alive and both out pointers are valid.
        check(unsafe { sys::omlx_payload_views(self.raw.as_ptr(), &mut views, &mut n_views) })?;
        if n_views == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: the payload owns n_views views until it is released, which needs ownership of self.
        let raw = unsafe { slice::from_raw_parts(views, n_views) };
        raw.iter()
            .map(|view| {
                let dtype = Dtype::from_code(view.dtype)
                    .ok_or_else(|| Error::Internal("payload has an unknown dtype".to_owned()))?;
                let shape = view
                    .shape
                    .get(..view.ndim as usize)
                    .ok_or_else(|| Error::Internal("payload has too many dimensions".to_owned()))?
                    .to_vec();
                // SAFETY: name is a NUL-terminated string owned by the payload.
                let name = unsafe { CStr::from_ptr(view.name) }
                    .to_str()
                    .map_err(|_| Error::Internal("payload name is not UTF-8".to_owned()))?;
                // SAFETY: data points at nbytes bytes owned by the payload.
                let data = unsafe { slice::from_raw_parts(view.data.cast::<u8>(), view.nbytes) };
                Ok(TensorView {
                    name,
                    dtype,
                    shape,
                    data,
                })
            })
            .collect()
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        // SAFETY: the handle came from omlx_cache_extract and is released exactly once.
        unsafe { sys::omlx_payload_release(self.raw.as_ptr()) };
    }
}
```

Replace `native/crates/omlx-engine/src/lib.rs` with (compared with Task 8: the crate doc mentions `Payload`, the exports add `Payload` and `TensorView`, `CACHE_END` is new, and the send check covers `Payload`):

```rust
// SPDX-License-Identifier: Apache-2.0
//! Safe wrapper over the native MLX engine.
//!
//! An [`Engine`] and its [`Sequence`]s belong to the thread that loaded the
//! engine. Both are `!Send`, so safe code cannot make the call that the C
//! library answers with `OMLX_E_WRONG_THREAD`. A [`Payload`] holds host bytes
//! and may move to another thread.

mod engine;
mod payload;

use std::ffi::CStr;

use omlx_engine_sys as sys;

pub use engine::{Engine, EngineInfo, Finish, SeqParams, Sequence, TokenEvent};
pub use payload::{Dtype, Payload, TensorView};

/// End bound for [`Sequence::extract`] that means "every token the cache holds".
pub const CACHE_END: u32 = sys::OMLX_CACHE_END;

/// A failed engine call: the status of `omlx_engine.h` with the message of `omlx_last_error`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("out of memory: {0}")]
    OutOfMemory(String),
    #[error("cache corrupt: {0}")]
    CacheCorrupt(String),
    #[error("overflow: {0}")]
    Overflow(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("wrong thread: {0}")]
    WrongThread(String),
    #[error("internal: {0}")]
    Internal(String),
}

/// Limits for the MLX allocator. A zero keeps the current limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeConfig {
    pub memory_limit_bytes: u64,
    pub cache_limit_bytes: u64,
}

/// Allocator counters of the MLX runtime in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStats {
    pub active_bytes: u64,
    pub cache_bytes: u64,
    pub peak_bytes: u64,
}

/// ABI version of the linked engine library.
pub fn abi_version() -> u32 {
    // SAFETY: the function takes no arguments and reads a constant.
    unsafe { sys::omlx_abi_version() }
}

/// Applies allocator limits to the MLX runtime.
pub fn init_runtime(config: RuntimeConfig) -> Result<(), Error> {
    let raw = sys::omlx_rt_config {
        struct_size: struct_size::<sys::omlx_rt_config>(),
        reserved: 0,
        memory_limit_bytes: config.memory_limit_bytes,
        cache_limit_bytes: config.cache_limit_bytes,
    };
    // SAFETY: raw is a valid omlx_rt_config for the duration of the call.
    check(unsafe { sys::omlx_rt_init(&raw) })
}

/// Reads the allocator counters of the MLX runtime.
pub fn memory_stats() -> Result<MemoryStats, Error> {
    let mut raw = sys::omlx_memory_stats {
        struct_size: struct_size::<sys::omlx_memory_stats>(),
        reserved: 0,
        active_bytes: 0,
        cache_bytes: 0,
        peak_bytes: 0,
    };
    // SAFETY: raw is a valid omlx_memory_stats that the call fills in.
    check(unsafe { sys::omlx_rt_memory(&mut raw) })?;
    Ok(MemoryStats {
        active_bytes: raw.active_bytes,
        cache_bytes: raw.cache_bytes,
        peak_bytes: raw.peak_bytes,
    })
}

pub(crate) fn struct_size<T>() -> u32 {
    size_of::<T>() as u32
}

pub(crate) fn check(status: sys::omlx_status) -> Result<(), Error> {
    if status == sys::OMLX_OK {
        return Ok(());
    }
    // SAFETY: omlx_last_error returns a NUL-terminated string that this thread owns
    // until its next engine call.
    let message = unsafe { CStr::from_ptr(sys::omlx_last_error()) }
        .to_string_lossy()
        .into_owned();
    Err(match status {
        sys::OMLX_UNSUPPORTED => Error::Unsupported(message),
        sys::OMLX_E_OOM => Error::OutOfMemory(message),
        sys::OMLX_E_CACHE_CORRUPT => Error::CacheCorrupt(message),
        sys::OMLX_E_OVERFLOW => Error::Overflow(message),
        sys::OMLX_E_INVALID => Error::Invalid(message),
        sys::OMLX_E_WRONG_THREAD => Error::WrongThread(message),
        _ => Error::Internal(message),
    })
}

trait AmbiguousIfSend<A> {
    fn probe() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

// Fails to compile if a handle becomes Send: the probe would then have two candidates.
const _: fn() = || {
    let _ = <Engine as AmbiguousIfSend<_>>::probe;
    let _ = <Sequence as AmbiguousIfSend<_>>::probe;
};

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<Payload>();
    assert_send::<Error>();
};
```

- [ ] **Step 4: Add extract and restore to `Sequence`**

In `native/crates/omlx-engine/src/engine.rs`, add `use std::ops::Range;` after `use std::ffi::CString;`, change `use crate::payload::Dtype;` to `use crate::payload::{Dtype, Payload, TensorView};`, and insert inside `impl Sequence`, after `prefill`:

```rust
    /// Copies the cache tokens in `tokens` into host memory. The end bound
    /// may be [`crate::CACHE_END`].
    pub fn extract(&self, tokens: Range<u32>) -> Result<Payload, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: the sequence is alive and the out pointer is valid.
        check(unsafe {
            sys::omlx_cache_extract(self.raw.as_ptr(), tokens.start, tokens.end, &mut raw)
        })?;
        NonNull::new(raw)
            .map(Payload::from_raw)
            .ok_or_else(|| Error::Internal("payload handle is null".to_owned()))
    }

    /// Fills the empty cache from blocks that cover consecutive token ranges.
    /// Each block lists keys then values for each layer; names are not read.
    /// A block that does not fit the model is [`Error::CacheCorrupt`] and
    /// leaves the cache empty.
    pub fn restore(&mut self, blocks: &[&[TensorView<'_>]]) -> Result<(), Error> {
        let mut raw_views = Vec::with_capacity(blocks.len());
        for block in blocks {
            let mut views = Vec::with_capacity(block.len());
            for tensor in *block {
                let mut shape = [0u64; sys::OMLX_MAX_DIMS];
                shape
                    .get_mut(..tensor.shape.len())
                    .ok_or_else(|| {
                        Error::CacheCorrupt("cache block has too many dimensions".to_owned())
                    })?
                    .copy_from_slice(&tensor.shape);
                views.push(sys::omlx_tensor_view {
                    struct_size: struct_size::<sys::omlx_tensor_view>(),
                    dtype: tensor.dtype.code(),
                    ndim: tensor.shape.len() as u32,
                    reserved: 0,
                    shape,
                    data: tensor.data.as_ptr().cast(),
                    nbytes: tensor.data.len(),
                    name: ptr::null(),
                });
            }
            raw_views.push(views);
        }
        let raw_blocks: Vec<sys::omlx_cache_block> = raw_views
            .iter()
            .map(|views| sys::omlx_cache_block {
                struct_size: struct_size::<sys::omlx_cache_block>(),
                reserved: 0,
                views: views.as_ptr(),
                n_views: views.len(),
            })
            .collect();
        // SAFETY: raw_blocks and raw_views outlive the call and the engine copies the bytes.
        check(unsafe {
            sys::omlx_cache_restore(self.raw.as_ptr(), raw_blocks.as_ptr(), raw_blocks.len())
        })
    }
```

- [ ] **Step 5: Run the tests and the linters**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine && cargo fmt -p omlx-engine --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-engine --all-targets -- -D warnings`
Expected: `tests/engine.rs` `test result: ok. 8 passed`, `tests/payload.rs` `test result: ok. 4 passed`; no fmt output; clippy `Finished` with no warnings.

- [ ] **Step 6: Commit**

```bash
git add native/crates/omlx-engine
git commit -m "feat(omlx-engine): cache payloads, extract and restore

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 10: Exit check (E9)

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8, 9

**Files:**
- Create (git-excluded workspace, not committed): `.superpowers/sdd/engine-spike/exit-results.md`

**Interfaces:**
- Consumes: everything Tasks 1 to 9 committed.
- Produces: `exit-results.md` with one line per E9 criterion and the commands' summary lines. No source file changes. If any check fails, stop and report the failing output instead of editing code in this task.

E9, as `.superpowers/tracks.md` states it, maps to these checks:

| Criterion | Evidence |
|---|---|
| Greedy ids for a batch of 3 with staggered insert and remove equal `BatchGenerator` for at least 64 steps | `test_engine_parity` `staggered_batch_matches_mlx_lm` and Rust `staggered_batch_matches_batch_generator`: 84 calls, 80 with events, widest batch 3 |
| Single-sequence logits within 1e-4 of mlx-lm | `test_llama` `logits_match_mlx_lm` (18 rows, two models); `test_engine_parity` and Rust `greedy_tokens_and_logprobs_match_mlx_lm` (log-probabilities of 4 steps) |
| Extract then restore continues with identical tokens | `test_engine_parity` `restored_cache_continues_with_identical_tokens`, Rust `extract_then_restore_continues_with_identical_tokens` |
| A call from a foreign thread returns `OMLX_E_WRONG_THREAD` | `test_engine_contract` `foreign_thread_calls_are_refused` (7 functions), Rust `omlx-engine-sys` `a_call_from_a_foreign_thread_is_wrong_thread` |
| The header compiles as C11 and C++20 | `abi_c11` (C11, `-Wpedantic -Werror`) and `src/engine.cpp` (C++20) |
| Native tests pass under ASan and UBSan | the `build/san` ctest run |

- [ ] **Step 1: The oracle still reproduces the committed goldens**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_engine_oracle.py`
Expected: `3 passed`.

- [ ] **Step 2: C++ tests, fresh build**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && rm -rf native/engine/build/exit && cmake -S native/engine -B native/engine/build/exit -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/exit -j2 && ctest --test-dir native/engine/build/exit --output-on-failure`
Expected: `100% tests passed, 0 tests failed out of 6` (`abi_c11`, `test_json`, `test_kv_cache`, `test_llama`, `test_engine_parity`, `test_engine_contract`).

- [ ] **Step 3: C++ tests under ASan and UBSan**

Run: `export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && rm -rf native/engine/build/san && cmake -S native/engine -B native/engine/build/san -G Ninja -DCMAKE_BUILD_TYPE=Debug -DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++ -DOMLX_ENGINE_SANITIZE=ON && ninja -C native/engine/build/san -j2 && ctest --test-dir native/engine/build/san --output-on-failure && ldd native/engine/build/san/tests/test_engine_contract | grep -cE 'libasan|libubsan'`
Expected: `100% tests passed, 0 tests failed out of 6`, then `2`.

- [ ] **Step 4: Rust crates, tests and lints**

Run: `cd native && export MLX_ROOT=/tmp/claude-0/s/147748966392/scratchpad/pyref/lib/python3.12/site-packages/mlx && CARGO_BUILD_JOBS=2 cargo test -p omlx-engine-sys -p omlx-engine && cargo fmt -p omlx-engine-sys -p omlx-engine --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-engine-sys -p omlx-engine --all-targets -- -D warnings`
Expected: `tests/engine.rs` 8 passed, `tests/payload.rs` 4 passed, `tests/abi.rs` 5 passed, the unit and doc test binaries 0 passed; no fmt output; clippy `Finished` with no warnings.

Run: `grep -rnE 'unwrap\(\)|expect\(|TODO|FIXME|println!|dbg!' native/crates/omlx-engine/src native/crates/omlx-engine-sys/src; grep -rnE 'TODO|FIXME|printf|std::cout|std::cerr' native/engine/src native/engine/include`
Expected: no output.

- [ ] **Step 5: The default workspace build does not need MLX**

Run: `cd native && env -u MLX_ROOT -u CMAKE_PREFIX_PATH CARGO_BUILD_JOBS=2 cargo build`
Expected: `Finished` (the default members do not include the engine crates).

- [ ] **Step 6: Record the results**

Write `.superpowers/sdd/engine-spike/exit-results.md` with: the branch head (`git rev-parse --short HEAD`), one line per row of the table above with `pass` and the test names that showed it, the summary lines of Steps 1 to 5, and the output of `git status --short` (expected: empty; if `native/Cargo.lock` shows as modified, leave it unstaged and say so). Nothing is committed in this task.
