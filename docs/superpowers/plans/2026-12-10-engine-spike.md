# Engine Spike Implementation Plan
DRAFT - tasks being written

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

Existing state at the base commit (the head of `claude/native-rewrite` when the chain starts; `7f79292` at planning time): `native/engine/` does not exist in git (only untracked empty directories may exist in a checkout). `native/crates/omlx-engine-sys` and `native/crates/omlx-engine` each hold `Cargo.toml` and a `src/lib.rs` with the SPDX line and a one-line crate doc comment. `tests/conformance/__init__.py`, `tests/conformance/extract/` (with other tracks' extractors) and `tests/conformance/goldens/unit/` exist; `tests/conformance/goldens/unit/engine/` does not. The paths of this plan do not collide with other tracks' files.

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
