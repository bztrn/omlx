# Protocol Units (omlx-parse) Implementation Plan

DRAFT - tasks being written

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Port the thinking parser, the in-scope tool-call parsers and `ToolCallStreamFilter` from Python to pure Rust in `native/crates/omlx-parse`, and prove them equal to the Python reference on recorded goldens, including at least 2,000 random chunkings per streaming corpus (exit criterion E8).

**Architecture:** Task 1 records goldens at the function boundary by running the existing Python tests in-process, logging every outermost call to an in-scope function, then recomputing each output on clean reference code. Tokenizer inputs are captured as data (attribute values and lookup answers), and the external parsers that stay in Python (the tokenizer's native `tool_parser` and the K2 Horizon `parse_tool_groups` patch) are captured as call transcripts. The Rust crate has a small `py` layer that reproduces the Python semantics the parsers depend on (str whitespace and `\w`, `int()`/`float()`, `repr(float)`, the `json` module, and the `ast` subset used by `literal_eval`/`unparse`), then the units themselves: `thinking`, `tools::{coerce, spans, dialects, gemma4, parse}` and `stream_filter`. External parsers come in through a trait so the goldens can replay them.

**Tech Stack:** Rust 1.97 (edition 2024, workspace `rust-version = "1.90"`), crates regex 1.13, serde_json 1.0 (`preserve_order`), indexmap 2.14, memchr 2.8, aho-corasick 1.1, thiserror 2.0, jsonschema 0.65 (`default-features = false`, added to omlx-parse in Task 10), proptest 1.12 (dev). Python 3.12.3 with pytest 9.1.1 for the extractors.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (track D, rulings R4 and R5, exit criterion E8).

---

## Global Constraints

Every task subagent must follow these. They restate the repository rules from `.superpowers/tracks.md`.

**Owned paths (do not create or edit anything else):**
- `native/crates/omlx-parse/**`
- `tests/conformance/extract/thinking.py`, `tests/conformance/extract/tool_calls.py`, `tests/conformance/extract/stream_filter.py`
- `tests/conformance/test_extract_thinking.py`, `tests/conformance/test_extract_tool_calls.py`, `tests/conformance/test_extract_stream_filter.py`
- `tests/conformance/goldens/unit/thinking/**`, `tests/conformance/goldens/unit/tool_calls/**`, `tests/conformance/goldens/unit/stream_filter/**`

Do not add `tests/conformance/extract/__init__.py` or any shared helper there: track C writes its own extractors into the same directory. The three extractors here share code only by importing `tool_calls.py` from their own directory.

**Repository rules:**
- Every new source file starts with an Apache-2.0 SPDX line: `// SPDX-License-Identifier: Apache-2.0` (Rust) or `# SPDX-License-Identifier: Apache-2.0` (Python, TOML, Markdown uses `<!-- SPDX-License-Identifier: Apache-2.0 -->`).
- No TODO/FIXME, no commented-out code, no debug prints (`println!`/`dbg!`/`eprintln!` only inside tests for failure messages is not allowed either; put details in assertion messages).
- Comments only for a non-obvious invariant, one or two lines, ASCII punctuation. Doc comments (`///`, `//!`) only on public items.
- Tests assert observable values exactly. No sleep-based waits.
- Do not skip, loosen or delete existing Python tests. Do not reformat lines you did not change.
- No `OMLX_*` environment variables that switch behaviour.
- Port behaviour; do not copy code from other projects unless their license allows it.
- Rust: `cargo fmt` clean; `cargo clippy --all-targets -- -D warnings` clean; no `unwrap()`/`expect()` outside tests and `main`; no `unsafe`; new dependencies only from `[workspace.dependencies]` in `native/Cargo.toml` (if one is truly needed beyond that, add it to the root and the crate and name it in your task report).
- Ruling R5 allows `fancy-regex` where a pattern needs look-around and forbids PCRE2. This plan writes the look-around and backreference patterns of the Python source as hand-written scanners, so no task adds `fancy-regex` either.
- `native/Cargo.lock`: the committed lock at `5e83f23` is stale and the first cargo command rewrites it. Never `git add native/Cargo.lock`.
- `tests/conformance/extract/` does not exist at the base commit; it works as an implicit namespace package. `tests/conformance/__init__.py` exists.
- Commit only your task's files, with a message ending in the attribution lines the orchestrator gives you.

**Commit trailer** for every commit in this plan (append after a blank line in the message):

```
Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
```

**Chains:** one implementation chain, `protocol-units` (Tasks 1 to 10, in order, one worktree), and the `exit` chain (Task 11, after merge).

**Environment (run exactly these):**
- Machine: Linux x86_64, 4 cores. `huggingface.co` is blocked: never download a model or tokenizer, and do not probe other hosts. Use Context7 (through ToolSearch) before using a crate API you have not used in this repository.
- Python venv: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12.3, pytest 9.1.1, ruff 0.17.7).
- Python tests, from the repo root: `python -m pytest -p no:cacheprovider -n 0 <files>`.
- Python lint, from the repo root: `ruff check <files> && ruff format --check <files>`.
- Rust, from `native/`: `CARGO_BUILD_JOBS=2 cargo test -p omlx-parse <args>`, `cargo fmt -p omlx-parse --check`, `CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`.
- The harmony tests try to download from openaipublic.blob.core.windows.net; the extractors pass `-k "not harmony"` to their corpus run.

**Semantics every Rust task must keep (verified against Python 3.12.3):**
- Python `str.isspace()`, `str.strip()`, `str.split()` and `re` `\s` all use the same set: Rust `char::is_whitespace()` plus U+001C..=U+001F. Use `omlx_parse::py::text::is_space` for all of them, never `char::is_whitespace` or `str::trim` alone.
- Python `re` `\w` is `[\p{L}\p{N}_]` in Rust regex (identical on every code point assigned in Unicode 15.0). The third-party `regex` module's `\w` and `\s` (used only in the Gemma4 fallback heads) are Rust regex `\w` and `\s`.
- Python string lengths, indexes and size limits count code points. Any limit or slice the Python code expresses with `len()` or `[:n]` (262144-char bounds, the 2 MiB envelope budget, partial-suffix caps 128 and 512, `marker[:n]`, `len(stripped) <= 5`, the 10-char head) is computed with `chars().count()` or `py::text::char_prefix`. Positions found by searching are byte offsets internally; convert only at public char-index boundaries (`_json_value_end`).
- Python `$` in `re` matches at the end or before a final `\n`; it appears only in the lost-`>` pattern of `repair_parameter_open_tags`.

## Review Focus

Each item names the test that guards it; the test lives in the owning task.

1. **Non-ASCII slicing and char-count limits.** Byte/char confusion panics on a char boundary or shifts a limit. Guard: `golden_spans.rs::json_value_end_counts_chars_not_bytes` and `golden_stream_filter.rs::cjk_prose_before_a_partial_marker` (Tasks 6 and 9).
2. **Python whitespace (`\x1c`..`\x1f`, U+3000).** `trim()` keeps `\x1c`, Python `strip()` removes it. Guard: `py_core.rs::is_space_matches_python` (Task 2) and `golden_thinking.rs::python_whitespace_around_leading_think` (Task 4).
3. **Number formatting in arguments.** Floats must print as Python `repr`, big ints exactly, `NaN`/`Infinity` as Python `json.dumps` does. Guard: `py_core.rs::float_repr_matches_python` and `golden_coerce.rs::coerce_numbers_like_python` (Tasks 2 and 5).
4. **Chunk boundaries inside multibyte markers.** A feed boundary inside `｜` of `<｜DSML｜tool_calls>` must withhold the partial marker, not leak or panic. Guard: `golden_stream_filter.rs::dsml_marker_split_inside_a_multibyte_char` plus the 2,079 recorded chunkings (Task 9).
5. **Adversarial size and nesting stay bounded and linear.** 262,144-char bounds, JSON depth and `ast` depth limits must return the Python outcome without stack overflow or quadratic rescans. Guard: `golden_spans.rs::json_value_end_bound_is_262144_chars` (Task 6), `py_expr.rs::hermes_depth_limits` (Task 3) and `golden_stream_filter.rs::long_unterminated_envelope_is_linear` (Task 9).

---

## File Structure

```
native/crates/omlx-parse/
  INVENTORY.md                 Task 1: in-scope and out-of-scope functions, owner task, golden file
  Cargo.toml                   Task 10 adds jsonschema
  src/lib.rs                   module declarations, crate docs
  src/py/mod.rs                PyErr, PyErrKind, re-exports
  src/py/text.rs               is_space, py_strip, is_word, char helpers
  src/py/value.rs              PyValue, PyInt, PyDict
  src/py/num.rs                float_repr, parse_int, parse_float
  src/py/json.rs               loads, raw_decode, dumps (Python json module semantics)
  src/py/expr.rs               Python expression subset: parse, literal_eval, unparse
  src/thinking.rs              think tags, extract_thinking, ThinkingParser, tokenizer helpers
  src/tools/mod.rs             ToolCall, TokenizerProfile, ExternalParsers, ParseResult
  src/tools/coerce.rs          argument serialization, tool-call building, parameter coercion
  src/tools/spans.rs           JSON value end, XML boundaries, marker spans, tag repair
  src/tools/dialects.rs        xml, namespaced, attribute, hermes, bracket parsers
  src/tools/gemma4.rs          Gemma4 args transcoding and fallback, name remap, K2 groups
  src/tools/parse.rs           parse_tool_calls and the public entry points
  src/stream_filter.rs         ToolCallStreamFilter and segments
  tests/common/mod.rs          golden IO, wire codec, record checker
  tests/common/tools.rs        tokenizer profile decoding, transcript replay, ToolCall wire
  tests/py_core.rs, tests/py_expr.rs, tests/golden_*.rs
tests/conformance/extract/{tool_calls,thinking,stream_filter}.py
tests/conformance/test_extract_{tool_calls,thinking,stream_filter}.py
tests/conformance/goldens/unit/{tool_calls,thinking,stream_filter}/*.jsonl
```

### Golden wire format (all tasks read this)

Each golden line is one JSON object written with `json.dumps(record, ensure_ascii=False)` (dict order preserved, no key sorting). Python values are encoded as:

| Python value | Wire |
|---|---|
| `None`, `bool`, `str` | JSON null, bool, string |
| `int` in i64 range | JSON number |
| other `int` | `{"$int": "<decimal>"}` |
| `float` | `{"$float": "<repr>"}`, or `"nan"`, `"inf"`, `"-inf"` |
| `list` | JSON array |
| `tuple` | `{"$tuple": [...]}` |
| `dict` with only `str` keys not starting with `$` | JSON object in insertion order |
| other `dict` | `{"$dict": [[key, value], ...]}` |
| anything else | `{"$opaque": "<type name>"}` |
| `ToolCall` (outputs only) | `{"$call": [name, arguments]}` (ids are random and omitted) |

Record shapes:
- `tool_calls/<fn>.jsonl`: `{"args": {<param>: <wire>}, "native": [...], "k2": [...], "out": <wire>}` or `"raises": "<ValueError|KeyError|TypeError|AttributeError|SyntaxError|RecursionError>"` instead of `out`. `_remap_tool_call_names` adds `"tool_calls_after"`. `args.tokenizer` is `null` or an object with any of `has_tool_calling` (bool), `tool_call_start`, `tool_call_end`, `chat_template`, `think_start`, `name_or_path` (string or null) and `tool_parser` (`null` or `{"module": str|null}`). `native` and `k2` are transcripts, in call order, of `{"text": str, "result": <wire>}` or `{"text": str, "raises": <class>}`.
- `stream_filter/sessions.jsonl` and `chunkings.jsonl`: `{"tokenizer", "tool_names": [sorted str], "consume_dsml_separator", "capture_ordered_segments", "k2", "ops": [...]}` (`chunkings` adds `"session"`, `"chunking"`). Ops: `{"op":"feed","text","out": str}`, `{"op":"finish","out": str}`, `{"op":"take_recovery_candidate","out": str}`, `{"op":"recovery_candidate_is_payload","out": bool}`, `{"op":"take_completed_envelopes","out":[str]}`, `{"op":"take_ordered_segments","out":[[kind,text]]}`, and the properties `completed_envelope_overflowed`, `envelope_open`, `call_markup_seen` with a bool `out`. The K2 transcript restarts from its first entry at every op.
- `thinking/<fn>.jsonl`: `{"args", "out"}`; `args.tokenizer` is `null` or captured facts `{"think_start"?, "think_end"?, "name_or_path"?, "think_start_id", "think_end_id", "token_ids": {tag: int|null}, "encodings": [[text, [int]|null]]}`. `thinking/parser_sessions.jsonl` and `parser_chunkings.jsonl`: `{"start_in_thinking", "leading_only", "ops": [{"op":"feed","text","out":[thinking, content]}, {"op":"finish","truncated","has_tool_calls","out":[thinking, content]}]}`.

### Golden record counts (Rust tests assert these exactly)

| File | Records |
|---|---|
| `tool_calls/_coerce_param_value.jsonl` | 20 |
| `tool_calls/_gemma4_args_to_json_robust.jsonl` | 24 |
| `tool_calls/_json_value_end.jsonl` | 20 |
| `tool_calls/_marker_payloads.jsonl` | 5 |
| `tool_calls/_parse_attribute_function_tool_calls.jsonl` | 2 |
| `tool_calls/_parse_bracket_tool_calls.jsonl` | 6 |
| `tool_calls/_parse_gemma4_tool_call_fallback.jsonl` | 32 (5 raise ValueError) |
| `tool_calls/_parse_hermes_tool_calls.jsonl` | 2 |
| `tool_calls/_parse_namespaced_tool_calls.jsonl` | 3 |
| `tool_calls/_parse_xml_tool_calls.jsonl` | 33 |
| `tool_calls/_remap_tool_call_names.jsonl` | 8 |
| `tool_calls/_repair_json_value.jsonl` | 3 |
| `tool_calls/_serialize_tool_call_arguments.jsonl` | 34 |
| `tool_calls/_strip_marker_spans.jsonl` | 3 |
| `tool_calls/_wrap_naked_function_calls.jsonl` | 5 |
| `tool_calls/extract_tool_calls_with_thinking.jsonl` | 43 |
| `tool_calls/parse_qwen_tool_calls.jsonl` | 7 |
| `tool_calls/parse_tool_calls.jsonl` | 714 |
| `tool_calls/parse_tool_calls_with_thinking_fallback.jsonl` | 6 |
| `tool_calls/repair_parameter_open_tags.jsonl` | 3 |
| `tool_calls/sanitize_tool_call_markup.jsonl` | 1 |
| `stream_filter/sessions.jsonl` | 305 |
| `stream_filter/chunkings.jsonl` | 2079 |
| `thinking/extract_thinking.jsonl` | 83 |
| `thinking/final_turn_start.jsonl` | 8 |
| `thinking/leading_thinking_only.jsonl` | 3 |
| `thinking/normalize_think_tags.jsonl` | 4 |
| `thinking/prompt_opens_thinking.jsonl` | 9 |
| `thinking/parser_sessions.jsonl` | 28 |
| `thinking/parser_chunkings.jsonl` | 2016 |

If a corpus test changes upstream, Task 1's extractor test fails first; regenerate the goldens with the extractor and update this table and the counts in the Rust tests in the same commit.

---

## Task List

| # | Title | Purpose |
|---|---|---|
| 1 | Inventory, golden extractors and committed goldens | Record every in-scope Python function at its boundary into JSONL goldens, with byte-reproduction tests |
| 2 | Python core semantics and the golden harness | `py::{text, value, num, json}` plus the Rust golden reader and wire codec |
| 3 | Python expression subset | `py::expr`: `ast.literal_eval` and `ast.unparse` for the Hermes and bracket dialects |
| 4 | Thinking parser | `thinking`: tag helpers, `extract_thinking`, `ThinkingParser`, against thinking goldens and 2,016 chunkings |
| 5 | Tool-call types and argument coercion | `tools` types, `ExternalParsers`, `tools::coerce` |
| 6 | Spans, boundaries and tag repair | `tools::spans`: JSON value end, XML boundaries, naked calls, marker spans |
| 7 | Dialect parsers | `tools::dialects`: xml, namespaced, attribute-function, hermes, bracket |
| 8 | Gemma4 arguments, name remap and K2 groups | `tools::gemma4` |
| 9 | Tool-call stream filter | `stream_filter::ToolCallStreamFilter`, against 305 sessions and 2,079 chunkings |
| 10 | Public parse entry points | `tools::parse`: `parse_tool_calls` and the thinking-aware wrappers |
| 11 | Exit check (E8) | Run every golden replay, lint, and the extractor reproduction tests on the merged branch |

---

### Task 1: Inventory, golden extractors and committed goldens

**Model:** sonnet
**Chain:** protocol-units
**Depends on:** none

**Files:**
- Create: `native/crates/omlx-parse/INVENTORY.md`
- Create: `tests/conformance/extract/tool_calls.py`, `tests/conformance/extract/thinking.py`, `tests/conformance/extract/stream_filter.py`
- Create: `tests/conformance/test_extract_tool_calls.py`, `tests/conformance/test_extract_thinking.py`, `tests/conformance/test_extract_stream_filter.py`
- Create (generated): `tests/conformance/goldens/unit/{tool_calls,thinking,stream_filter}/*.jsonl`

**Interfaces:**
- Consumes: `omlx/api/thinking.py`, `omlx/api/tool_calling.py`, `omlx/patches/k2_horizon/tool_parser.py` (read only) and the corpus tests listed in the extractors.
- Produces: the 30 golden files with the record shapes and counts in the plan header; `python tests/conformance/extract/<unit>.py [--out DIR]` writes `DIR/<unit>/*.jsonl` (default `tests/conformance/goldens/unit`).

- [ ] **Step 1: Write the inventory.** Create `native/crates/omlx-parse/INVENTORY.md` with exactly this content:

````markdown
<!-- SPDX-License-Identifier: Apache-2.0 -->
# omlx-parse inventory

Source of truth for what the crate ports. Line numbers are `omlx/api/*.py` at base commit 5e83f23.

## In scope

| Python (file:line) | Rust | Task | Golden |
|---|---|---|---|
| thinking.py:29 `normalize_think_tags` | `thinking::normalize_think_tags` | 4 | thinking/normalize_think_tags |
| thinking.py:45-114 tokenizer helpers | `thinking::ThinkingTokenizer` + private helpers | 4 | via callers |
| thinking.py:115 `final_turn_start` | `thinking::final_turn_start` | 4 | thinking/final_turn_start |
| thinking.py:132 `leading_thinking_only` | `thinking::leading_thinking_only` | 4 | thinking/leading_thinking_only |
| thinking.py:147 `prompt_opens_thinking` | `thinking::prompt_opens_thinking` | 4 | thinking/prompt_opens_thinking |
| thinking.py:202,302 `extract_thinking`, `_extract_leading_thinking` | `thinking::extract_thinking` | 4 | thinking/extract_thinking |
| thinking.py:322-520 `ThinkingParser` | `thinking::ThinkingParser` | 4 | thinking/parser_sessions, parser_chunkings |
| tool_calling.py:106 `_serialize_tool_call_arguments` | `tools::coerce::serialize_tool_call_arguments` | 5 | tool_calls/_serialize_tool_call_arguments |
| tool_calling.py:156 `_build_tool_call` | `tools::coerce::build_tool_call` | 5 | via callers |
| tool_calling.py:189 `ToolCallExtraction` | `tools::ToolCallExtraction` | 5 | via callers |
| tool_calling.py:208-354 coercion helpers | private in `tools::coerce` | 5 | via callers |
| tool_calling.py:274 `_repair_json_value` | `tools::coerce::repair_json_value` | 5 | tool_calls/_repair_json_value |
| tool_calling.py:355 `_coerce_param_value` | `tools::coerce::coerce_param_value` | 5 | tool_calls/_coerce_param_value |
| tool_calling.py:492 `_json_value_end` | `tools::spans::json_value_end` | 6 | tool_calls/_json_value_end |
| tool_calling.py:535-752 XML boundaries, naked functions | `tools::spans` | 6 | tool_calls/_wrap_naked_function_calls |
| tool_calling.py:753 `repair_parameter_open_tags` | `tools::spans::repair_parameter_open_tags` | 6 | tool_calls/repair_parameter_open_tags |
| tool_calling.py:758-858 parameter and attribute iterators | `tools::spans` | 6 | via callers |
| tool_calling.py:859-958 marker spans | `tools::spans::{marker_payloads, strip_marker_spans}` | 6 | tool_calls/_marker_payloads, _strip_marker_spans |
| tool_calling.py:959 `_parse_xml_tool_calls` | `tools::dialects::parse_xml_tool_calls` | 7 | tool_calls/_parse_xml_tool_calls |
| tool_calling.py:1070 `_parse_namespaced_tool_calls` | `tools::dialects::parse_namespaced_tool_calls` | 7 | tool_calls/_parse_namespaced_tool_calls |
| tool_calling.py:1118 `_parse_attribute_function_tool_calls` | `tools::dialects::parse_attribute_function_tool_calls` | 7 | tool_calls/_parse_attribute_function_tool_calls |
| tool_calling.py:1195 `_parse_hermes_tool_calls` | `tools::dialects::parse_hermes_tool_calls` | 7 | tool_calls/_parse_hermes_tool_calls |
| tool_calling.py:1295 `_parse_bracket_tool_calls` | `tools::dialects::parse_bracket_tool_calls` | 7 | tool_calls/_parse_bracket_tool_calls |
| tool_calling.py:1380-1896 Gemma4 args | `tools::gemma4` | 8 | tool_calls/_gemma4_args_to_json_robust |
| tool_calling.py:1897 `_parse_gemma4_tool_call_fallback` | `tools::gemma4::parse_gemma4_tool_call_fallback` | 8 | tool_calls/_parse_gemma4_tool_call_fallback |
| tool_calling.py:1966 `_remap_tool_call_names` | `tools::gemma4::remap_tool_call_names` | 8 | tool_calls/_remap_tool_call_names |
| tool_calling.py:2009 `_parse_k2_tool_calls` | `tools::gemma4::parse_k2_tool_calls` | 8 | via callers |
| tool_calling.py:2030-2352 `parse_tool_calls` | `tools::parse::parse_tool_calls` | 10 | tool_calls/parse_tool_calls |
| tool_calling.py:2355 `sanitize_tool_call_markup` | `tools::parse::sanitize_tool_call_markup` | 10 | tool_calls/sanitize_tool_call_markup |
| tool_calling.py:2376,2389 `_extract_tool_names`, `_opens_call` | `tools::{extract_tool_names, opens_call}` | 5 | via callers |
| tool_calling.py:2396 `parse_qwen_tool_calls` | `tools::parse::parse_qwen_tool_calls` | 10 | tool_calls/parse_qwen_tool_calls |
| tool_calling.py:2516 `extract_tool_calls_with_thinking` | `tools::parse::extract_tool_calls_with_thinking` | 10 | tool_calls/extract_tool_calls_with_thinking |
| tool_calling.py:2656 `parse_tool_calls_with_thinking_fallback` | `tools::parse::parse_tool_calls_with_thinking_fallback` | 10 | tool_calls/parse_tool_calls_with_thinking_fallback |
| tool_calling.py:2689 `ToolCallStreamSegment` | `stream_filter::StreamSegment` | 9 | stream_filter/* |
| tool_calling.py:2696-3868 `ToolCallStreamFilter` | `stream_filter::ToolCallStreamFilter` | 9 | stream_filter/sessions, chunkings |

## Out of scope

| Python | Reason |
|---|---|
| thinking.py:522 `ThinkingBudgetProcessor` | ruling R4: logits processor, stays with the engine |
| tool_calling.py:39,53 `_template_safe_description`, `_copy_schema_with_template_defaults`; `convert_tools_for_template`, `enrich_tool_params_for_gemma4`, `restore_gemma4_param_names`, `format_tool_call_for_message` | prompt-side template helpers, not output parsing |
| `validate_json_schema`, `extract_json_from_text`, `_extract_json_span`, `parse_json_output`, `build_json_system_prompt` | structured-output helpers, not tool-call parsing |
| `tokenizer.tool_parser` (mlx-lm and mlx-vlm parsers: qwen3_coder, json_tools, gemma4, mistral, pythonic, deepseek_v41) | ruling R5: external callable, reached through `tools::ExternalParsers::native`, replayed from transcripts in goldens |
| `omlx/patches/**` parsers, including `omlx.patches.k2_horizon.tool_parser.parse_tool_groups` | ruling R5: external callable, reached through `tools::ExternalParsers::k2_groups` |

## Accepted divergences

- Lone surrogate code points cannot exist in Rust `String`: a JSON `\ud800` escape without a pair decodes to U+FFFD. Goldens contain none (the extractor refuses them).
- `ast` features outside the subset the parsers can observe (lambda, comprehensions, f-strings, walrus, starred targets) are treated as `SyntaxError` by `py::expr`; Python would parse them and the Hermes parser would then drop the call or keep it as unparsed text. Goldens contain none.
- Python recursion limits are matched at the thresholds measured on Python 3.12.3 from a shallow stack (JSON 9997 levels, `ast.parse` 200 brackets, `ast.unparse` 329 nested binary operations); deeper stacks in the server may hit Python's limit earlier.
````

- [ ] **Step 2: Create the shared extractor.** Create `tests/conformance/extract/tool_calls.py` with exactly this content:

```python
# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for the tool-call parsers.

Runs the existing tool-calling tests with the reference functions wrapped,
keeps the inputs of every top-level call, then recomputes each output on
clean reference code with external parsers replayed from transcripts.
Also holds the recording framework the thinking and stream_filter
extractors import.
"""

import argparse
import builtins
import inspect
import json
import logging
import math
import random
import sys
import threading
import types
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import pytest  # noqa: E402

GOLDEN_ROOT = ROOT / "tests" / "conformance" / "goldens" / "unit"
MAX_RECORD_BYTES = 16384
MAX_CHUNKED_CHARS = 2048
MIN_CHUNKINGS = 2000
PYTEST_ARGS = ["-p", "no:cacheprovider", "-n", "0", "-q", "-k", "not harmony"]
CAUGHT = (
    "ValueError",
    "KeyError",
    "TypeError",
    "AttributeError",
    "SyntaxError",
    "RecursionError",
)


class UnsupportedError(Exception):
    """An input that the wire format or the replay cannot represent."""


def _check_str(s):
    if any(0xD800 <= ord(ch) <= 0xDFFF for ch in s):
        raise UnsupportedError("lone surrogate")
    return s


def enc(v):
    """Encode a Python value as JSON that keeps int, float, tuple and dict exact."""
    if v is None or v is True or v is False:
        return v
    if isinstance(v, int):
        return v if -(2**63) <= v < 2**63 else {"$int": str(v)}
    if isinstance(v, float):
        if math.isnan(v):
            return {"$float": "nan"}
        if math.isinf(v):
            return {"$float": "inf" if v > 0 else "-inf"}
        return {"$float": repr(v)}
    if isinstance(v, str):
        return _check_str(v)
    if isinstance(v, list):
        return [enc(x) for x in v]
    if isinstance(v, tuple):
        return {"$tuple": [enc(x) for x in v]}
    if isinstance(v, dict):
        if all(isinstance(k, str) and not k.startswith("$") for k in v):
            return {_check_str(k): enc(x) for k, x in v.items()}
        return {"$dict": [[enc(k), enc(x)] for k, x in v.items()]}
    return {"$opaque": type(v).__name__}


def dec(w):
    """Inverse of ``enc``; opaque values cannot be rebuilt."""
    if isinstance(w, list):
        return [dec(x) for x in w]
    if isinstance(w, dict):
        if len(w) == 1:
            ((k, x),) = w.items()
            if k == "$int":
                return int(x)
            if k == "$float":
                return float(x)
            if k == "$tuple":
                return tuple(dec(i) for i in x)
            if k == "$dict":
                return {dec(a): dec(b) for a, b in x}
            if k == "$opaque":
                raise UnsupportedError("opaque value")
        return {k: dec(x) for k, x in w.items()}
    return w


def error_name(exc):
    """Name of the first exception class the parse chain distinguishes."""
    for cls in type(exc).__mro__:
        if cls.__name__ in CAUGHT:
            return cls.__name__
    return "Exception"


_RAISE = {name: getattr(builtins, name) for name in CAUGHT}
_RAISE["Exception"] = Exception

_state = threading.local()


def depth():
    return getattr(_state, "depth", 0)


class Replay:
    """External parser that answers from a transcript, in call order."""

    def __init__(self, entries, module=None):
        self.entries = list(entries)
        self.index = 0
        self.__module__ = module

    def __call__(self, text, tools=None):
        if self.index >= len(self.entries):
            raise UnsupportedError("transcript exhausted")
        entry = self.entries[self.index]
        self.index += 1
        if entry["text"] != text:
            raise UnsupportedError("transcript mismatch")
        if "raises" in entry:
            raise _RAISE[entry["raises"]]("replayed")
        return dec(entry["result"])


class Logged:
    """Wraps an external parser and appends each answer to ``log``."""

    def __init__(self, inner, log):
        self.inner = inner
        self.log = log
        self.__module__ = getattr(inner, "__module__", None)

    def __call__(self, text, tools=None):
        try:
            result = self.inner(text, tools)
        except Exception as exc:
            self.log.append({"text": text, "raises": error_name(exc)})
            raise
        self.log.append({"text": text, "result": enc(result)})
        return result


TOK_ATTRS = (
    "has_tool_calling",
    "tool_call_start",
    "tool_call_end",
    "chat_template",
    "think_start",
    "name_or_path",
)
_MISSING = object()


def capture_tokenizer(tok):
    """Tokenizer attributes the tool-call code reads, or None for no tokenizer."""
    if tok is None:
        return None
    profile = {}
    for attr in TOK_ATTRS:
        value = getattr(tok, attr, _MISSING)
        if value is _MISSING:
            continue
        if value is not None and not isinstance(value, (str, bool)):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        profile[attr] = value
    parser = getattr(tok, "tool_parser", _MISSING)
    if parser is not _MISSING:
        if parser is None:
            profile["tool_parser"] = None
        elif callable(parser):
            module = getattr(parser, "__module__", None)
            profile["tool_parser"] = {
                "module": module if isinstance(module, str) else None
            }
        else:
            raise UnsupportedError("tokenizer.tool_parser is not callable")
    return profile


def rebuild_tokenizer(profile, native):
    if profile is None:
        return None
    attrs = dict(profile)
    parser = attrs.pop("tool_parser", _MISSING)
    tok = types.SimpleNamespace(**attrs)
    if parser is not _MISSING:
        tok.tool_parser = None if parser is None else Replay(native, parser["module"])
    return tok


class K2Hook:
    """Routes the K2 Horizon group parser through a log or a replay."""

    def __init__(self):
        import omlx.patches.k2_horizon.tool_parser as k2

        self.module = k2
        self.real = k2.parse_tool_groups

    def log_into(self, log):
        real = self.real

        def logged(text, tools=None):
            try:
                cleaned, calls = real(text, tools)
            except Exception as exc:
                log.append({"text": text, "raises": error_name(exc)})
                raise
            log.append({"text": text, "result": enc([cleaned, calls])})
            return cleaned, calls

        self.module.parse_tool_groups = logged

    def replay(self, entries):
        replay = Replay(entries)

        def replayed(text, tools=None):
            cleaned, calls = replay(text, tools)
            return cleaned, calls

        self.module.parse_tool_groups = replayed

    def restore(self):
        self.module.parse_tool_groups = self.real


def run_corpus(test_files, install, uninstall):
    """Run the corpus tests in-process with recording hooks installed."""
    install()
    try:
        pytest.main([*PYTEST_ARGS, *[str(ROOT / f) for f in test_files]])
    finally:
        uninstall()


def write_jsonl(path, records):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        for rec in records:
            fh.write(json.dumps(rec, ensure_ascii=False) + "\n")


def keep_small(records, dropped):
    """Deduplicate by canonical JSON and drop records over the size cap."""
    seen = set()
    out = []
    for rec in records:
        line = json.dumps(rec, ensure_ascii=False)
        if line in seen:
            continue
        seen.add(line)
        if len(line.encode("utf-8")) > MAX_RECORD_BYTES:
            dropped["oversized"] = dropped.get("oversized", 0) + 1
            continue
        out.append(rec)
    return out


def chunkings(text, count, seed):
    """``count`` random splits of ``text`` into non-empty chunks."""
    rng = random.Random(seed)
    result = []
    for _ in range(count):
        chunks = []
        pos = 0
        while pos < len(text):
            size = rng.choice((1, 1, 2, 3, 4, 5, 8, 13, 32))
            chunks.append(text[pos : pos + size])
            pos += size
        result.append(chunks)
    return result


# ---------------------------------------------------------------------------
# tool_calls unit
# ---------------------------------------------------------------------------

CORPUS = [
    "tests/test_tool_calling.py",
    "tests/test_output_parser.py",
    "tests/test_deepseek_v41_tool_output.py",
    "tests/test_k2_tool_protocol.py",
    "tests/test_parser_tool_calls.py",
]
FUNCS = [
    "parse_tool_calls",
    "parse_qwen_tool_calls",
    "extract_tool_calls_with_thinking",
    "parse_tool_calls_with_thinking_fallback",
    "sanitize_tool_call_markup",
    "repair_parameter_open_tags",
    "_coerce_param_value",
    "_json_value_end",
    "_marker_payloads",
    "_strip_marker_spans",
    "_parse_xml_tool_calls",
    "_parse_namespaced_tool_calls",
    "_parse_attribute_function_tool_calls",
    "_parse_hermes_tool_calls",
    "_parse_bracket_tool_calls",
    "_parse_gemma4_tool_call_fallback",
    "_gemma4_args_to_json_robust",
    "_repair_json_value",
    "_serialize_tool_call_arguments",
    "_wrap_naked_function_calls",
    "_remap_tool_call_names",
]


def enc_out(v):
    """Encode a parser result; tool-call ids are random and left out."""
    from omlx.api.openai_models import ToolCall
    from omlx.api.tool_calling import ToolCallExtraction

    if isinstance(v, ToolCall):
        return {"$call": [v.function.name, v.function.arguments]}
    if isinstance(v, ToolCallExtraction):
        return {
            "cleaned_text": v.cleaned_text,
            "tool_calls": enc_out(v.tool_calls),
            "cleaned_thinking": v.cleaned_thinking,
            "tool_calls_from_thinking": v.tool_calls_from_thinking,
            "parse_errors": list(v.parse_errors),
        }
    if isinstance(v, list):
        return [enc_out(x) for x in v]
    if isinstance(v, tuple):
        return {"$tuple": [enc_out(x) for x in v]}
    return enc(v)


def enc_arg(name, value):
    if name == "tokenizer":
        return capture_tokenizer(value)
    if name == "tool_calls":
        return [enc_out(c) for c in value] if isinstance(value, list) else enc(value)
    return enc(value)


def dec_arg(name, wire, native):
    from omlx.api.openai_models import FunctionCall, ToolCall

    if name == "tokenizer":
        return rebuild_tokenizer(wire, native)
    if name == "tool_calls" and isinstance(wire, list):
        return [
            ToolCall(
                id="call_0",
                type="function",
                function=FunctionCall(name=c["$call"][0], arguments=c["$call"][1]),
            )
            for c in wire
        ]
    return dec(wire)


def record_tool_calls():
    import omlx.api.tool_calling as tc

    originals = {name: getattr(tc, name) for name in FUNCS}
    k2 = K2Hook()
    raw = []
    dropped = {}

    def wrap(name):
        orig = originals[name]
        sig = inspect.signature(orig)

        def wrapper(*args, **kwargs):
            if depth():
                return orig(*args, **kwargs)
            _state.depth = 1
            try:
                try:
                    bound = sig.bind(*args, **kwargs)
                    rec = {
                        "fn": name,
                        "args": {k: enc_arg(k, v) for k, v in bound.arguments.items()},
                    }
                except UnsupportedError as exc:
                    dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                    return orig(*args, **kwargs)
                tok = bound.arguments.get("tokenizer")
                native, k2_log = [], []
                rec["native"], rec["k2"] = native, k2_log
                raw.append(rec)
                k2.log_into(k2_log)
                real = getattr(tok, "tool_parser", None) if tok is not None else None
                swapped = False
                if callable(real):
                    try:
                        tok.tool_parser = Logged(real, native)
                        swapped = True
                    except Exception:
                        rec["unsupported"] = True
                try:
                    return orig(*args, **kwargs)
                finally:
                    if swapped:
                        tok.tool_parser = real
                    k2.restore()
            finally:
                _state.depth = 0

        return wrapper

    def install():
        for name in FUNCS:
            setattr(tc, name, wrap(name))

    def uninstall():
        for name in FUNCS:
            setattr(tc, name, originals[name])

    run_corpus(CORPUS, install, uninstall)
    logging.disable(logging.CRITICAL)

    out = []
    for rec in raw:
        if rec.pop("unsupported", False):
            dropped["tokenizer setattr"] = dropped.get("tokenizer setattr", 0) + 1
            continue
        try:
            args = {k: dec_arg(k, w, rec["native"]) for k, w in rec["args"].items()}
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        k2.replay(rec["k2"])
        try:
            result = {"out": enc_out(originals[rec["fn"]](**args))}
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        except Exception as exc:
            result = {"raises": error_name(exc)}
        finally:
            k2.restore()
        if rec["fn"] == "_remap_tool_call_names":
            result["tool_calls_after"] = enc_out(args["tool_calls"])
        if isinstance(args.get("parse_errors"), list):
            result["parse_errors_after"] = list(args["parse_errors"])
        rec.update(result)
        out.append(rec)
    return keep_small(out, dropped), dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    records, dropped = record_tool_calls()
    by_fn = {}
    for rec in records:
        by_fn.setdefault(rec.pop("fn"), []).append(rec)
    for name in FUNCS:
        write_jsonl(opts.out / "tool_calls" / f"{name}.jsonl", by_fn.get(name, []))
    print(
        json.dumps(
            {
                "records": {k: len(v) for k, v in sorted(by_fn.items())},
                "dropped": dropped,
            },
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
```

- [ ] **Step 3: Create the thinking extractor.** Create `tests/conformance/extract/thinking.py` with exactly this content:

```python
# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for the thinking parser.

Records the top-level calls the thinking tests make to the functions of
``omlx/api/thinking.py`` and every ``ThinkingParser`` they drive, then
recomputes the outputs on clean reference code. Tokenizers are captured as
the answers the parser's helpers give for the strings it can ask about.
"""

import argparse
import inspect
import json
import logging
import sys
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from tool_calls import (  # noqa: E402
    GOLDEN_ROOT,
    MAX_CHUNKED_CHARS,
    MIN_CHUNKINGS,
    UnsupportedError,
    _state,
    chunkings,
    depth,
    enc,
    error_name,
    keep_small,
    run_corpus,
    write_jsonl,
)

CORPUS = [
    "tests/test_thinking.py",
    "tests/test_thinking_budget.py",
    "tests/test_thinking_toggle.py",
    "tests/test_output_parser.py",
    "tests/test_tool_calling.py",
]
FUNCS = [
    "normalize_think_tags",
    "extract_thinking",
    "prompt_opens_thinking",
    "final_turn_start",
    "leading_thinking_only",
]
_MISSING = object()


def capture_thinking_tokenizer(tok, prompt):
    """Answers of the thinking helpers for every string they may look up."""
    import omlx.api.thinking as th

    if tok is None:
        return None
    facts = {}
    for attr in ("think_start", "think_end", "name_or_path"):
        value = th._safe_tokenizer_attr(tok, attr, _MISSING)
        if value is _MISSING or value is None:
            continue
        if not isinstance(value, str):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        facts[attr] = value
    for attr in ("think_start_id", "think_end_id"):
        value = th._safe_tokenizer_attr(tok, attr)
        if value is not None and not isinstance(value, int):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        facts[attr] = th._single_token_id(value)
    think_tag = facts.get("think_start") or th._OPEN_TAG
    tags = sorted({*th._TURN_START_TAGS, think_tag, th._CLOSE_TAG})
    facts["token_ids"] = {tag: th._convert_token_to_id(tok, tag) for tag in tags}
    texts = sorted(
        {
            facts.get("think_end") or th._CLOSE_TAG,
            *([prompt] if isinstance(prompt, str) else []),
        }
    )
    facts["encodings"] = [[t, th._encode_prompt_ids(tok, t)] for t in texts]
    return facts


def rebuild_thinking_tokenizer(facts):
    if facts is None:
        return None
    ids = facts["token_ids"]
    encodings = dict((t, e) for t, e in facts["encodings"])

    def convert_tokens_to_ids(token):
        if token not in ids:
            raise UnsupportedError("token id not captured")
        if ids[token] is None:
            raise KeyError(token)
        return ids[token]

    def encode(text, add_special_tokens=False):
        if text not in encodings:
            raise UnsupportedError("encoding not captured")
        if encodings[text] is None:
            raise ValueError(text)
        return list(encodings[text])

    tok = types.SimpleNamespace(
        convert_tokens_to_ids=convert_tokens_to_ids, encode=encode
    )
    for attr in (
        "think_start",
        "think_end",
        "name_or_path",
        "think_start_id",
        "think_end_id",
    ):
        if facts.get(attr) is not None:
            setattr(tok, attr, facts[attr])
    return tok


def record_thinking():
    import omlx.api.thinking as th

    originals = {name: getattr(th, name) for name in FUNCS}
    parser_cls = th.ThinkingParser
    raw, sessions, dropped = [], [], {}

    def wrap(name):
        orig = originals[name]
        sig = inspect.signature(orig)

        def wrapper(*args, **kwargs):
            if depth():
                return orig(*args, **kwargs)
            _state.depth = 1
            try:
                bound = sig.bind(*args, **kwargs)
                try:
                    rec = {"fn": name, "args": {}}
                    for key, value in bound.arguments.items():
                        if key == "tokenizer":
                            rec["args"][key] = capture_thinking_tokenizer(
                                value, bound.arguments.get("prompt")
                            )
                        elif key == "prompt_token_ids":
                            rec["args"][key] = (
                                None if value is None else [int(v) for v in value]
                            )
                        else:
                            rec["args"][key] = enc(value)
                    raw.append(rec)
                except UnsupportedError as exc:
                    dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                return orig(*args, **kwargs)
            finally:
                _state.depth = 0

        return wrapper

    class Recording(parser_cls):
        def __init__(self, start_in_thinking=False, leading_only=False):
            super().__init__(
                start_in_thinking=start_in_thinking, leading_only=leading_only
            )
            self._golden = None
            if not depth():
                self._golden = {
                    "start_in_thinking": bool(start_in_thinking),
                    "leading_only": bool(leading_only),
                    "ops": [],
                }
                sessions.append(self._golden)

        def feed(self, text):
            if self._golden is not None:
                self._golden["ops"].append({"op": "feed", "text": text})
            return parser_cls.feed(self, text)

        def finish(self, *, truncated=False, has_tool_calls=False):
            if self._golden is not None:
                self._golden["ops"].append(
                    {
                        "op": "finish",
                        "truncated": bool(truncated),
                        "has_tool_calls": bool(has_tool_calls),
                    }
                )
            return parser_cls.finish(
                self, truncated=truncated, has_tool_calls=has_tool_calls
            )

    def install():
        for name in FUNCS:
            setattr(th, name, wrap(name))
        th.ThinkingParser = Recording

    def uninstall():
        for name in FUNCS:
            setattr(th, name, originals[name])
        th.ThinkingParser = parser_cls

    run_corpus(CORPUS, install, uninstall)
    logging.disable(logging.CRITICAL)

    records = []
    for rec in raw:
        args = dict(rec["args"])
        try:
            if "tokenizer" in args:
                args["tokenizer"] = rebuild_thinking_tokenizer(args["tokenizer"])
            out = originals[rec["fn"]](**args)
            rec["out"] = enc(list(out) if isinstance(out, tuple) else out)
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        except Exception as exc:
            rec["raises"] = error_name(exc)
        records.append(rec)

    def replay(session, ops):
        parser = parser_cls(
            start_in_thinking=session["start_in_thinking"],
            leading_only=session["leading_only"],
        )
        out = []
        for op in ops:
            if op["op"] == "feed":
                result = parser.feed(op["text"])
            else:
                result = parser.finish(
                    truncated=op["truncated"], has_tool_calls=op["has_tool_calls"]
                )
            out.append({**op, "out": list(result)})
        return out

    recorded = [s for s in sessions if s["ops"]]
    for session in recorded:
        session["ops"] = replay(session, session["ops"])
    recorded = keep_small(recorded, dropped)

    # Derived cases: whole-text extraction of every session text, and the
    # final turn marker of every prompt the tokenizer cases tokenized.
    for session in recorded:
        text = "".join(op["text"] for op in session["ops"] if op["op"] == "feed")
        for truncated in (False, True):
            args = {
                "text": text,
                "truncated": truncated,
                "start_in_thinking": session["start_in_thinking"],
                "leading_only": session["leading_only"],
            }
            records.append(
                {
                    "fn": "extract_thinking",
                    "args": args,
                    "out": list(originals["extract_thinking"](**args)),
                }
            )
    for rec in list(records):
        facts = (
            rec["args"].get("tokenizer")
            if rec["fn"] == "prompt_opens_thinking"
            else None
        )
        if not facts:
            continue
        ids = rec["args"].get("prompt_token_ids")
        if ids is None:
            ids = dict(map(tuple, facts["encodings"])).get(rec["args"]["prompt"])
        if ids is None:
            continue
        args = {"tokenizer": facts, "prompt_token_ids": ids}
        out = originals["final_turn_start"](rebuild_thinking_tokenizer(facts), ids)
        records.append({"fn": "final_turn_start", "args": args, "out": out})
    records = keep_small(records, dropped)

    eligible = []
    for session in recorded:
        ops = session["ops"]
        feeds = 0
        while feeds < len(ops) and ops[feeds]["op"] == "feed":
            feeds += 1
        text = "".join(op["text"] for op in ops[:feeds])
        if (
            feeds
            and all(op["op"] != "feed" for op in ops[feeds:])
            and len(text) <= MAX_CHUNKED_CHARS
        ):
            eligible.append((session, text, ops[feeds:]))
    per = max(4, -(-MIN_CHUNKINGS // max(1, len(eligible))))
    chunked = []
    for index, (session, text, tail) in enumerate(eligible):
        for k, chunks in enumerate(chunkings(text, per, f"thinking:{index}")):
            ops = [{"op": "feed", "text": c} for c in chunks]
            ops += [{key: v for key, v in t.items() if key != "out"} for t in tail]
            chunked.append(
                {
                    "start_in_thinking": session["start_in_thinking"],
                    "leading_only": session["leading_only"],
                    "session": index,
                    "chunking": k,
                    "ops": replay(session, ops),
                }
            )
    return records, recorded, chunked, dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    records, sessions, chunked, dropped = record_thinking()
    by_fn = {}
    for rec in records:
        by_fn.setdefault(rec.pop("fn"), []).append(rec)
    for name in FUNCS:
        write_jsonl(opts.out / "thinking" / f"{name}.jsonl", by_fn.get(name, []))
    write_jsonl(opts.out / "thinking" / "parser_sessions.jsonl", sessions)
    write_jsonl(opts.out / "thinking" / "parser_chunkings.jsonl", chunked)
    print(
        json.dumps(
            {
                "records": {k: len(v) for k, v in sorted(by_fn.items())},
                "sessions": len(sessions),
                "chunkings": len(chunked),
                "dropped": dropped,
            },
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
```

- [ ] **Step 4: Create the stream-filter extractor.** Create `tests/conformance/extract/stream_filter.py` with exactly this content:

```python
# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for ToolCallStreamFilter.

Every filter the corpus tests construct becomes a session: its
configuration and the public calls made on it. Each session is replayed on
clean reference code, and sessions that only feed text and then finish are
replayed again over random chunkings of the same text.
"""

import argparse
import json
import logging
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from tool_calls import (  # noqa: E402
    CORPUS,
    GOLDEN_ROOT,
    MAX_CHUNKED_CHARS,
    MIN_CHUNKINGS,
    K2Hook,
    UnsupportedError,
    _state,
    capture_tokenizer,
    chunkings,
    depth,
    enc,
    error_name,
    keep_small,
    rebuild_tokenizer,
    run_corpus,
    write_jsonl,
)

METHODS = (
    "feed",
    "finish",
    "take_recovery_candidate",
    "recovery_candidate_is_payload",
    "take_completed_envelopes",
    "take_ordered_segments",
)
PROPERTIES = ("completed_envelope_overflowed", "envelope_open", "call_markup_seen")


def enc_result(value):
    from omlx.api.tool_calling import ToolCallStreamSegment

    if isinstance(value, list):
        return [enc_result(v) for v in value]
    if isinstance(value, ToolCallStreamSegment):
        return [value.kind, value.text]
    return enc(value)


def replay_ops(flt, ops, k2, k2_log):
    out = []
    for op in ops:
        k2.replay(k2_log)
        try:
            name = op["op"]
            if name in PROPERTIES:
                value = getattr(flt, name)
            elif name == "feed":
                value = flt.feed(op["text"])
            else:
                value = getattr(flt, name)()
            out.append({**op, "out": enc_result(value)})
        except UnsupportedError:
            raise
        except Exception as exc:
            out.append({**op, "raises": error_name(exc)})
        finally:
            k2.restore()
    return out


def record_sessions():
    import omlx.api.tool_calling as tc

    original = tc.ToolCallStreamFilter
    k2 = K2Hook()
    sessions = []
    dropped = {}

    class Recording(original):
        def __init__(self, tokenizer, **kwargs):
            super().__init__(tokenizer, **kwargs)
            self._golden = None
            if depth():
                return
            try:
                self._golden = {
                    "tokenizer": capture_tokenizer(tokenizer),
                    "tool_names": sorted(self._registered_tool_names),
                    "consume_dsml_separator": kwargs.get(
                        "consume_dsml_separator", True
                    ),
                    "capture_ordered_segments": kwargs.get(
                        "capture_ordered_segments", False
                    ),
                    "ops": [],
                    "k2": [],
                }
            except UnsupportedError as exc:
                dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                return
            sessions.append(self._golden)

    def method(name):
        def call(self, *args):
            if self._golden is None or depth():
                return getattr(original, name)(self, *args)
            op = {"op": name}
            if name == "feed":
                op["text"] = args[0]
            self._golden["ops"].append(op)
            _state.depth = 1
            k2.log_into(self._golden["k2"])
            try:
                return getattr(original, name)(self, *args)
            finally:
                k2.restore()
                _state.depth = 0

        return call

    def prop(name):
        def get(self):
            if self._golden is not None and not depth():
                self._golden["ops"].append({"op": name})
            return getattr(original, name).fget(self)

        return property(get)

    for name in METHODS:
        setattr(Recording, name, method(name))
    for name in PROPERTIES:
        setattr(Recording, name, prop(name))

    def install():
        tc.ToolCallStreamFilter = Recording

    def uninstall():
        tc.ToolCallStreamFilter = original

    run_corpus(CORPUS, install, uninstall)
    logging.disable(logging.CRITICAL)

    def build(session):
        tok = rebuild_tokenizer(session["tokenizer"], [])
        return original(
            tok,
            tools=session["tool_names"] or None,
            consume_dsml_separator=session["consume_dsml_separator"],
            capture_ordered_segments=session["capture_ordered_segments"],
        )

    recorded = []
    for session in sessions:
        if not session["ops"]:
            continue
        try:
            session["ops"] = replay_ops(
                build(session), session["ops"], k2, session["k2"]
            )
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        recorded.append(session)
    recorded = keep_small(recorded, dropped)

    eligible = []
    for session in recorded:
        ops = session["ops"]
        feeds = 0
        while feeds < len(ops) and ops[feeds]["op"] == "feed":
            feeds += 1
        text = "".join(op["text"] for op in ops[:feeds])
        if (
            feeds
            and all(op["op"] != "feed" for op in ops[feeds:])
            and len(text) <= MAX_CHUNKED_CHARS
        ):
            eligible.append((session, text, ops[feeds:]))
    per = max(4, -(-MIN_CHUNKINGS // max(1, len(eligible))))
    chunked = []
    for index, (session, text, tail) in enumerate(eligible):
        for k, chunks in enumerate(chunkings(text, per, f"stream_filter:{index}")):
            ops = [{"op": "feed", "text": c} for c in chunks] + [
                {"op": t["op"]} for t in tail
            ]
            try:
                replayed = replay_ops(build(session), ops, k2, session["k2"])
            except UnsupportedError as exc:
                dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                continue
            chunked.append(
                {
                    **{k2_: v for k2_, v in session.items() if k2_ != "ops"},
                    "session": index,
                    "chunking": k,
                    "ops": replayed,
                }
            )
    return recorded, chunked, dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    recorded, chunked, dropped = record_sessions()
    write_jsonl(opts.out / "stream_filter" / "sessions.jsonl", recorded)
    write_jsonl(opts.out / "stream_filter" / "chunkings.jsonl", chunked)
    print(
        json.dumps(
            {"sessions": len(recorded), "chunkings": len(chunked), "dropped": dropped},
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
```

- [ ] **Step 5: Write the failing reproduction tests.** Create the three files below exactly.

`tests/conformance/test_extract_tool_calls.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The tool_calls golden extractor reproduces the committed goldens."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UNIT = "tool_calls"
GOLDENS = ROOT / "tests" / "conformance" / "goldens" / "unit" / UNIT


def test_extractor_reproduces_goldens(tmp_path):
    script = ROOT / "tests" / "conformance" / "extract" / f"{UNIT}.py"
    subprocess.run(
        [sys.executable, str(script), "--out", str(tmp_path)],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )
    fresh = tmp_path / UNIT
    names = sorted(p.name for p in GOLDENS.glob("*.jsonl"))
    assert names
    assert sorted(p.name for p in fresh.glob("*.jsonl")) == names
    for name in names:
        assert (fresh / name).read_bytes() == (GOLDENS / name).read_bytes(), name
```

`tests/conformance/test_extract_thinking.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The thinking golden extractor reproduces the committed goldens."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UNIT = "thinking"
GOLDENS = ROOT / "tests" / "conformance" / "goldens" / "unit" / UNIT


def test_extractor_reproduces_goldens(tmp_path):
    script = ROOT / "tests" / "conformance" / "extract" / f"{UNIT}.py"
    subprocess.run(
        [sys.executable, str(script), "--out", str(tmp_path)],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )
    fresh = tmp_path / UNIT
    names = sorted(p.name for p in GOLDENS.glob("*.jsonl"))
    assert names
    assert sorted(p.name for p in fresh.glob("*.jsonl")) == names
    for name in names:
        assert (fresh / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_parser_chunkings_cover_the_streaming_bar():
    lines = (
        (GOLDENS / "parser_chunkings.jsonl").read_text(encoding="utf-8").splitlines()
    )
    assert len(lines) >= 2000
```

`tests/conformance/test_extract_stream_filter.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The stream_filter golden extractor reproduces the committed goldens."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UNIT = "stream_filter"
GOLDENS = ROOT / "tests" / "conformance" / "goldens" / "unit" / UNIT


def test_extractor_reproduces_goldens(tmp_path):
    script = ROOT / "tests" / "conformance" / "extract" / f"{UNIT}.py"
    subprocess.run(
        [sys.executable, str(script), "--out", str(tmp_path)],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )
    fresh = tmp_path / UNIT
    names = sorted(p.name for p in GOLDENS.glob("*.jsonl"))
    assert names
    assert sorted(p.name for p in fresh.glob("*.jsonl")) == names
    for name in names:
        assert (fresh / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_chunkings_cover_the_streaming_bar():
    lines = (GOLDENS / "chunkings.jsonl").read_text(encoding="utf-8").splitlines()
    assert len(lines) >= 2000
```

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_tool_calls.py tests/conformance/test_extract_thinking.py tests/conformance/test_extract_stream_filter.py`
Expected: FAIL, `assert names` (no goldens yet) in the three reproduction tests, and `FileNotFoundError` in the two chunking-count tests.

- [ ] **Step 6: Generate the goldens.** From the repo root, with the venv active:

```bash
python tests/conformance/extract/tool_calls.py
python tests/conformance/extract/stream_filter.py
python tests/conformance/extract/thinking.py
```

Each run takes 10 to 40 s and prints pytest output from the corpus run (failures inside the corpus, such as the timing test `test_unwind_stays_linear...`, are expected because calls are wrapped; the extractor ignores the corpus exit code). The last JSON line of each run's combined output is a summary (the thinking run ends with a nanobind leak notice after it; ignore that). Expected summaries:
- tool_calls: `"dropped": {"oversized": 4010}` (the `_json_value_end` performance inputs) and record counts matching the header table.
- stream_filter: `{"chunkings": 2079, "dropped": {"oversized": 7}, "sessions": 305}`.
- thinking: `{"chunkings": 2016, "dropped": {"tokenizer.think_start is MagicMock": 2}, "records": {"extract_thinking": 83, "final_turn_start": 8, "leading_thinking_only": 3, "normalize_think_tags": 4, "prompt_opens_thinking": 9}, "sessions": 28}`.

Then check the counts: `wc -l tests/conformance/goldens/unit/*/*.jsonl` must match the header table file by file (30 files, `5509 total`). Sizes (`du -sh tests/conformance/goldens/unit/*`): 2.9M stream_filter, 872K thinking, 2.2M tool_calls.

- [ ] **Step 7: Verify determinism and lint.**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_tool_calls.py tests/conformance/test_extract_thinking.py tests/conformance/test_extract_stream_filter.py`
Expected: `5 passed` (about 45 s).

Run: `ruff check tests/conformance/extract/ tests/conformance/test_extract_*.py && ruff format --check tests/conformance/extract/ tests/conformance/test_extract_*.py`
Expected: `All checks passed!` and `6 files already formatted` (ruff also prints a deprecation warning about top-level linter settings in `pyproject.toml`; ignore it).

- [ ] **Step 8: Commit.**

```bash
git add native/crates/omlx-parse/INVENTORY.md tests/conformance/extract/tool_calls.py tests/conformance/extract/thinking.py tests/conformance/extract/stream_filter.py tests/conformance/test_extract_tool_calls.py tests/conformance/test_extract_thinking.py tests/conformance/test_extract_stream_filter.py tests/conformance/goldens/unit/tool_calls tests/conformance/goldens/unit/thinking tests/conformance/goldens/unit/stream_filter
git commit -F - <<'MSG'
test: add omlx-parse inventory and function-boundary goldens

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

