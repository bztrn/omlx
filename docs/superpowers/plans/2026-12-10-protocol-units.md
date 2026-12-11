# Protocol Units (omlx-parse) Implementation Plan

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
3. **Number formatting in arguments.** Floats must print as Python `repr`, big ints exactly, `NaN`/`Infinity` as Python `json.dumps` does, `1e400` as `inf`. Guard: `py_core.rs::float_repr_matches_python`, `golden_coerce.rs::coerce_numbers_like_python` and `golden_coerce.rs::build_tool_call_drops_unserializable_arguments` (Tasks 2 and 5).
4. **Chunk boundaries inside multibyte markers.** A feed boundary inside `｜` of `<｜DSML｜tool_calls>` must withhold the partial marker, not leak or panic. Guard: `golden_stream_filter.rs::dsml_marker_split_inside_a_multibyte_char` plus the 2,079 recorded chunkings (Task 9).
5. **Adversarial size and nesting stay bounded and linear.** 262,144-char bounds, JSON depth and `ast` depth limits must return the Python outcome without stack overflow or quadratic rescans. Guard: `golden_spans.rs::json_value_end_bound_is_262144_chars` (Task 6), `py_expr.rs::hermes_depth_limits` (Task 3), `golden_dialects.rs::hermes_drops_a_call_too_deep_to_render` (Task 7) and `golden_stream_filter.rs::long_unterminated_envelope_is_linear` (Task 9).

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
  tests/common/mod.rs          Task 2: golden IO, wire codec, record checker
  tests/common/tools.rs        Task 5: tokenizer profile decoding, transcript replay, ToolCall wire
  tests/py_core.rs, tests/golden_wire.rs (Task 2), tests/py_expr.rs (3), golden_thinking.rs (4),
  golden_coerce.rs (5), golden_spans.rs (6), golden_dialects.rs (7), golden_gemma4.rs (8),
  golden_stream_filter.rs (9), golden_parse.rs (10)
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
| 10 | Public parse entry points | `tools::parse`: `parse_tool_calls`, `parse_qwen_tool_calls` and the thinking-aware wrappers (they use the stream filter) |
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
- Python recursion limits are matched at the thresholds measured on Python 3.12.3 from a shallow stack (JSON 9997 levels, `ast.parse` 200 brackets, `ast.unparse` 330 nested binary operations); deeper stacks in the server may hit Python's limit earlier.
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

### Task 2: Python core semantics and the golden harness

**Model:** sonnet
**Chain:** protocol-units
**Depends on:** 1

**Files:**
- Modify: `native/crates/omlx-parse/src/lib.rs`
- Create: `native/crates/omlx-parse/src/py/mod.rs`, `src/py/text.rs`, `src/py/value.rs`, `src/py/num.rs`, `src/py/json.rs`
- Create: `native/crates/omlx-parse/tests/common/mod.rs`, `tests/py_core.rs`, `tests/golden_wire.rs`

**Interfaces:**
- Consumes: the goldens from Task 1 (read through `tests/common`).
- Produces (all `pub`; later tasks use exactly these names):

```rust
// omlx_parse::py
pub enum PyErrKind { ValueError, KeyError, TypeError, AttributeError, SyntaxError, RecursionError }
impl PyErrKind { pub fn name(self) -> &'static str; pub fn from_name(name: &str) -> Option<Self>; }
pub struct PyErr { pub kind: PyErrKind, pub message: String }   // thiserror, Display "<Kind>: <message>"
impl PyErr { pub fn new(kind: PyErrKind, message: impl Into<String>) -> Self; }
pub use value::{PyDict, PyInt, PyValue};

// omlx_parse::py::text
pub const RE_WORD: &str;  pub const RE_SPACE: &str;
pub fn is_space(c: char) -> bool;            // str.isspace(), re \s
pub fn is_word(c: char) -> bool;             // re \w
pub fn py_strip(s: &str) -> &str;  pub fn py_lstrip(s: &str) -> &str;  pub fn py_rstrip(s: &str) -> &str;
pub fn char_len(s: &str) -> usize;  pub fn char_to_byte(s: &str, chars: usize) -> usize;  pub fn char_prefix(s: &str, chars: usize) -> &str;

// omlx_parse::py::value
pub struct PyInt(/* canonical decimal */);
impl PyInt { pub fn from_decimal(s: &str) -> Option<Self>; pub fn from_i64(v: i64) -> Self; pub fn as_str(&self) -> &str; pub fn to_i64(&self) -> Option<i64>; pub fn is_zero(&self) -> bool; }
pub enum PyValue { None, Bool(bool), Int(PyInt), Float(f64), Str(String), List(Vec<PyValue>), Tuple(Vec<PyValue>), Dict(PyDict), Opaque(String) }
impl PyValue { pub fn type_name(&self) -> &'static str; pub fn as_str(&self) -> Option<&str>; pub fn as_dict(&self) -> Option<&PyDict>; pub fn truthy(&self) -> bool; }
pub struct PyDict;  // Python key identity: 1 == 1.0 == True
impl PyDict { pub fn new() -> Self; pub fn insert(&mut self, key: PyValue, value: PyValue) -> Result<(), PyErr>; pub fn get(&self, key: &PyValue) -> Option<&PyValue>; pub fn get_str(&self, key: &str) -> Option<&PyValue>; pub fn iter(&self) -> impl Iterator<Item = (&PyValue, &PyValue)>; pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool; }

// omlx_parse::py::num
pub fn decimal_digit(c: char) -> Option<u8>;              // Unicode Nd value
pub fn float_repr(x: f64) -> String;                      // repr(float), finite x
pub fn parse_int(s: &str) -> Result<PyInt, PyErr>;        // int(str)
pub fn parse_float(s: &str) -> Result<f64, PyErr>;        // float(str)

// omlx_parse::py::json
pub const MAX_DEPTH: usize = 9997;
pub fn loads(s: &str, strict: bool) -> Result<PyValue, PyErr>;                 // json.loads(s, strict=strict)
pub fn raw_decode(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr>;   // JSONDecoder(strict=strict).raw_decode, byte offsets
pub fn dumps(v: &PyValue) -> Result<String, PyErr>;                            // json.dumps(v, ensure_ascii=False)

// tests/common/mod.rs (test-only harness every later golden test uses)
pub fn golden_path(rel: &str) -> PathBuf;
pub fn read_jsonl(rel: &str) -> Vec<Value>;
pub fn from_wire(w: &Value) -> PyValue;
pub fn to_wire(v: &PyValue) -> Value;
pub fn raises(rec: &Value) -> Option<PyErrKind>;
pub fn arg<'a>(rec: &'a Value, name: &str) -> &'a Value;
pub fn arg_str<'a>(rec: &'a Value, name: &str) -> &'a str;
pub fn label(rec: &Value) -> String;
pub fn check_records(rel: &str, expected_len: usize, run: impl Fn(&Value) -> Result<Value, PyErr>);
```

**Python semantics these modules reproduce (each verified on Python 3.12.3; the tests pin them):**
- `is_space` is `char::is_whitespace` plus U+001C..U+001F; the `py_*strip` family strips `is_space`. `is_word` is `[\p{L}\p{N}_]`.
- `PyDict`: `Bool`, `Int` and integral `Float` of equal value are one key (`{1: 'a', True: 'b', 1.0: 'c'}` is `{1: 'c'}`); the first key object and its position are kept, the last value wins; NaN keys never match; `List`, `Dict` and `Opaque` keys are `TypeError`.
- `float_repr` is shortest round-trip digits, fixed notation when `-4 <= exp < 16`, else `d[.ddd]e+XX`. The second `format!` with explicit precision corrects Rust's `{:e}` on midpoint cases.
- `parse_int` / `parse_float` strip `char::is_whitespace` only (`int("12\x1c")` raises), accept Unicode `Nd` digits and single underscores between digits, limit ints to 4300 digits.
- `loads`: JSON whitespace is only space, tab, LF, CR; `NaN`/`Infinity`/`-Infinity` accepted; a BOM, trailing data and (when `strict`) raw control characters are `ValueError`; a lone surrogate escape decodes to U+FFFD (accepted divergence); nesting beyond `MAX_DEPTH` is `RecursionError`. Iterative, no recursion.
- `dumps`: separators `", "` and `": "`, escapes `"` `\\` `\n` `\r` `\t` `\b` `\f` and other C0 controls as lowercase `\u00XX`, everything else raw.

- [ ] **Step 1: Create the golden harness.** Create `native/crates/omlx-parse/tests/common/mod.rs` with exactly:

```rust
// SPDX-License-Identifier: Apache-2.0
#![allow(dead_code)]

use std::path::PathBuf;

use omlx_parse::py::num::float_repr;
use omlx_parse::py::{PyDict, PyErr, PyErrKind, PyInt, PyValue};
use serde_json::{Map, Value, json};

pub fn golden_path(rel: &str) -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/conformance/goldens/unit/"
    ))
    .join(rel)
}

pub fn read_jsonl(rel: &str) -> Vec<Value> {
    let path = golden_path(rel);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.lines()
        .map(|line| serde_json::from_str(line).expect("golden line is JSON"))
        .collect()
}

pub fn from_wire(w: &Value) -> PyValue {
    match w {
        Value::Null => PyValue::None,
        Value::Bool(b) => PyValue::Bool(*b),
        Value::Number(n) => {
            PyValue::Int(PyInt::from_i64(n.as_i64().expect("plain numbers are i64")))
        }
        Value::String(s) => PyValue::Str(s.clone()),
        Value::Array(items) => PyValue::List(items.iter().map(from_wire).collect()),
        Value::Object(map) => {
            if map.len() == 1 {
                let (tag, x) = map.iter().next().expect("one entry");
                match tag.as_str() {
                    "$int" => {
                        let digits = x.as_str().expect("$int holds a string");
                        return PyValue::Int(PyInt::from_decimal(digits).expect("$int is decimal"));
                    }
                    "$float" => {
                        return PyValue::Float(match x.as_str().expect("$float holds a string") {
                            "nan" => f64::NAN,
                            "inf" => f64::INFINITY,
                            "-inf" => f64::NEG_INFINITY,
                            s => s.parse().expect("$float is a float repr"),
                        });
                    }
                    "$tuple" => {
                        let items = x.as_array().expect("$tuple holds a list");
                        return PyValue::Tuple(items.iter().map(from_wire).collect());
                    }
                    "$dict" => {
                        let mut dict = PyDict::new();
                        for pair in x.as_array().expect("$dict holds pairs") {
                            dict.insert(from_wire(&pair[0]), from_wire(&pair[1]))
                                .expect("$dict keys are hashable");
                        }
                        return PyValue::Dict(dict);
                    }
                    "$opaque" => {
                        return PyValue::Opaque(
                            x.as_str().expect("$opaque holds a name").to_string(),
                        );
                    }
                    _ => {}
                }
            }
            let mut dict = PyDict::new();
            for (k, x) in map {
                dict.insert(PyValue::Str(k.clone()), from_wire(x))
                    .expect("str keys are hashable");
            }
            PyValue::Dict(dict)
        }
    }
}

pub fn to_wire(v: &PyValue) -> Value {
    match v {
        PyValue::None => Value::Null,
        PyValue::Bool(b) => Value::Bool(*b),
        PyValue::Int(i) => match i.to_i64() {
            Some(n) => json!(n),
            None => json!({"$int": i.as_str()}),
        },
        PyValue::Float(x) => {
            let repr = if x.is_nan() {
                "nan".to_string()
            } else if x.is_infinite() {
                if *x > 0.0 { "inf" } else { "-inf" }.to_string()
            } else {
                float_repr(*x)
            };
            json!({"$float": repr})
        }
        PyValue::Str(s) => Value::String(s.clone()),
        PyValue::List(items) => Value::Array(items.iter().map(to_wire).collect()),
        PyValue::Tuple(items) => json!({"$tuple": items.iter().map(to_wire).collect::<Vec<_>>()}),
        PyValue::Dict(dict) => {
            let plain = dict
                .iter()
                .all(|(k, _)| matches!(k, PyValue::Str(s) if !s.starts_with('$')));
            if plain {
                let mut map = Map::new();
                for (k, x) in dict.iter() {
                    if let PyValue::Str(s) = k {
                        map.insert(s.clone(), to_wire(x));
                    }
                }
                Value::Object(map)
            } else {
                let pairs: Vec<Value> = dict
                    .iter()
                    .map(|(k, x)| json!([to_wire(k), to_wire(x)]))
                    .collect();
                json!({"$dict": pairs})
            }
        }
        PyValue::Opaque(name) => json!({"$opaque": name}),
    }
}

pub fn err_name(e: &PyErr) -> &'static str {
    e.kind.name()
}

pub fn raises(rec: &Value) -> Option<PyErrKind> {
    rec.get("raises")
        .and_then(Value::as_str)
        .map(|n| PyErrKind::from_name(n).unwrap_or_else(|| panic!("unknown error class {n}")))
}

pub fn arg<'a>(rec: &'a Value, name: &str) -> &'a Value {
    rec["args"].get(name).unwrap_or(&Value::Null)
}

pub fn arg_str<'a>(rec: &'a Value, name: &str) -> &'a str {
    arg(rec, name)
        .as_str()
        .unwrap_or_else(|| panic!("args.{name} is a string"))
}

pub fn label(rec: &Value) -> String {
    let s = rec["args"].to_string();
    s.chars().take(200).collect()
}

/// Runs every record of a golden file and fails with the first mismatches.
pub fn check_records(rel: &str, expected_len: usize, run: impl Fn(&Value) -> Result<Value, PyErr>) {
    let records = read_jsonl(rel);
    assert_eq!(records.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (i, rec) in records.iter().enumerate() {
        let got = run(rec);
        let ok = match (raises(rec), &got) {
            (Some(kind), Err(e)) => e.kind == kind,
            (None, Ok(v)) => *v == rec["out"],
            _ => false,
        };
        if !ok {
            let expected = rec.get("raises").unwrap_or(&rec["out"]);
            failures.push(format!(
                "{rel}#{i} args={} expected={expected} got={got:?}",
                label(rec)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} records differ:\n{}",
        failures.len(),
        records.len(),
        failures
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
```

- [ ] **Step 2: Write the failing tests.** Create `native/crates/omlx-parse/tests/py_core.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::to_wire;
use omlx_parse::py::json::{MAX_DEPTH, dumps, loads, raw_decode};
use omlx_parse::py::num::{float_repr, parse_float, parse_int};
use omlx_parse::py::text::{char_len, char_prefix, char_to_byte, is_space, is_word, py_strip};
use omlx_parse::py::{PyDict, PyErrKind, PyInt, PyValue};
use serde_json::json;

fn s(v: &str) -> PyValue {
    PyValue::Str(v.to_string())
}

fn int(v: i64) -> PyValue {
    PyValue::Int(PyInt::from_i64(v))
}

#[test]
fn is_space_matches_python() {
    for cp in 0..=0x10FFFFu32 {
        if let Some(c) = char::from_u32(cp) {
            let expected = c.is_whitespace() || (0x1c..=0x1f).contains(&cp);
            assert_eq!(is_space(c), expected, "U+{cp:04X}");
        }
    }
    assert!(is_space('\u{3000}'));
    assert!(is_space('\u{1c}'));
    assert!(!is_space('\u{200b}'));
    assert_eq!(py_strip("\u{1c} a b\u{3000}\u{1f}"), "a b");
}

#[test]
fn word_class_and_char_helpers() {
    assert!(is_word('_') && is_word('a') && is_word('数') && is_word('٣') && is_word('²'));
    assert!(!is_word('-') && !is_word(' ') && !is_word('｜'));
    assert_eq!(char_len("a数b"), 3);
    assert_eq!(char_to_byte("a数b", 2), 4);
    assert_eq!(char_to_byte("a数b", 9), 5);
    assert_eq!(char_prefix("<｜DSML｜", 2), "<｜");
}

#[test]
fn float_repr_matches_python() {
    let cases: [(f64, &str); 16] = [
        (0.1, "0.1"),
        (1e16, "1e+16"),
        (1e-5, "1e-05"),
        (0.0001, "0.0001"),
        (123456789012345680.0, "1.2345678901234568e+17"),
        (1.0, "1.0"),
        (-0.0, "-0.0"),
        (2.5, "2.5"),
        (1e15, "1000000000000000.0"),
        (5e-324, "5e-324"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (0.1 + 0.2, "0.30000000000000004"),
        (1.0 / 3.0, "0.3333333333333333"),
        (100.0, "100.0"),
        (1e22, "1e+22"),
        (9007199254740993.0, "9007199254740992.0"),
    ];
    for (x, want) in cases {
        assert_eq!(float_repr(x), want);
    }
}

#[test]
fn dict_merges_equal_keys_like_python() {
    let mut d = PyDict::new();
    d.insert(int(1), s("a")).unwrap();
    d.insert(PyValue::Bool(true), s("b")).unwrap();
    d.insert(PyValue::Float(1.0), s("c")).unwrap();
    d.insert(s("k"), s("v")).unwrap();
    let pairs: Vec<_> = d.iter().map(|(k, v)| (to_wire(k), to_wire(v))).collect();
    assert_eq!(
        pairs,
        vec![(json!(1), json!("c")), (json!("k"), json!("v"))]
    );
    let err = d.insert(PyValue::List(vec![]), s("x")).unwrap_err();
    assert_eq!(err.kind, PyErrKind::TypeError);
}

#[test]
fn parse_int_matches_python() {
    let ok = [
        (" 12 ", "12"),
        ("1_000", "1000"),
        ("٣", "3"),
        ("+7", "7"),
        ("-0", "0"),
        ("00012", "12"),
        ("\u{3000}12\u{3000}", "12"),
        ("12\u{85}", "12"),
        ("\t12\n", "12"),
        ("99999999999999999999999", "99999999999999999999999"),
    ];
    for (text, want) in ok {
        assert_eq!(parse_int(text).unwrap().as_str(), want, "{text:?}");
    }
    for text in [
        "1.0", "0x10", "1__0", "_1", "12\u{1c}", "\u{1c}12", "", "abc",
    ] {
        assert_eq!(
            parse_int(text).unwrap_err().kind,
            PyErrKind::ValueError,
            "{text:?}"
        );
    }
    assert!(parse_int(&"9".repeat(4300)).is_ok());
    assert!(parse_int(&"9".repeat(4301)).is_err());
}

#[test]
fn parse_float_matches_python() {
    let ok = [
        ("٣.٥", 3.5),
        (".5", 0.5),
        ("5.", 5.0),
        ("1e3", 1000.0),
        ("1_0.5", 10.5),
        (" 2.5\n", 2.5),
        ("\u{3000}12\u{3000}", 12.0),
    ];
    for (text, want) in ok {
        assert_eq!(parse_float(text).unwrap(), want, "{text:?}");
    }
    assert_eq!(parse_float("inf").unwrap(), f64::INFINITY);
    assert_eq!(parse_float("-INF").unwrap(), f64::NEG_INFINITY);
    assert_eq!(parse_float("infinity").unwrap(), f64::INFINITY);
    assert!(parse_float("nAn").unwrap().is_nan());
    for text in ["abc", "1e", "0x1p3", "12\u{1c}", ""] {
        assert_eq!(
            parse_float(text).unwrap_err().kind,
            PyErrKind::ValueError,
            "{text:?}"
        );
    }
}

#[test]
fn json_dumps_matches_python() {
    let v = loads(r#"{"a": [1, 2.5, null, true], "f": -0.0, "g": 1000000000000000000000000000000, "h": 1e16}"#, true).unwrap();
    assert_eq!(
        dumps(&v).unwrap(),
        r#"{"a": [1, 2.5, null, true], "f": -0.0, "g": 1000000000000000000000000000000, "h": 1e+16}"#
    );
    let text = s("x\"\\\n\r\t\u{8}\u{c}\u{1}\u{7f}\u{2028}é");
    assert_eq!(
        dumps(&text).unwrap(),
        "\"x\\\"\\\\\\n\\r\\t\\b\\f\\u0001\u{7f}\u{2028}é\""
    );
    let specials = PyValue::List(vec![
        PyValue::Float(f64::NAN),
        PyValue::Float(f64::INFINITY),
        PyValue::Float(f64::NEG_INFINITY),
    ]);
    assert_eq!(dumps(&specials).unwrap(), "[NaN, Infinity, -Infinity]");
    let mut keys = PyDict::new();
    keys.insert(PyValue::Float(2.5), int(1)).unwrap();
    keys.insert(PyValue::None, int(2)).unwrap();
    keys.insert(PyValue::Bool(false), int(3)).unwrap();
    assert_eq!(
        dumps(&PyValue::Dict(keys)).unwrap(),
        r#"{"2.5": 1, "null": 2, "false": 3}"#
    );
    let mut bad = PyDict::new();
    bad.insert(PyValue::Tuple(vec![int(1)]), int(1)).unwrap();
    let err = dumps(&PyValue::Dict(bad)).unwrap_err();
    assert_eq!(err.kind, PyErrKind::TypeError);
    assert!(
        err.message
            .starts_with("keys must be str, int, float, bool or None")
    );
    assert_eq!(
        dumps(&PyValue::Tuple(vec![int(1), s("a")])).unwrap(),
        r#"[1, "a"]"#
    );
}

#[test]
fn json_loads_matches_python() {
    assert_eq!(
        to_wire(&loads(r#"{"a": 1, "a": 2, "b": 3}"#, true).unwrap()),
        json!({"a": 2, "b": 3})
    );
    assert_eq!(to_wire(&loads("-0", true).unwrap()), json!(0));
    assert_eq!(
        to_wire(&loads("1E5", true).unwrap()),
        json!({"$float": "100000.0"})
    );
    assert_eq!(
        to_wire(&loads("1e400", true).unwrap()),
        json!({"$float": "inf"})
    );
    assert_eq!(
        to_wire(&loads("[NaN, -Infinity]", true).unwrap()),
        json!([{"$float": "nan"}, {"$float": "-inf"}])
    );
    assert_eq!(to_wire(&loads(r#""😀""#, true).unwrap()), json!("😀"));
    assert_eq!(to_wire(&loads(" \n[1]\t", true).unwrap()), json!([1]));
    for bad in [
        "01",
        "1.",
        "[1,]",
        "\"abc",
        "\u{feff}[]",
        "[] x",
        "  ",
        "\"a\u{1}\"",
        "",
    ] {
        assert_eq!(
            loads(bad, true).unwrap_err().kind,
            PyErrKind::ValueError,
            "{bad:?}"
        );
    }
    assert_eq!(
        to_wire(&loads("\"a\u{1}\"", false).unwrap()),
        json!("a\u{1}")
    );
    assert!(loads(&"9".repeat(4300), true).is_ok());
    assert_eq!(
        loads(&"9".repeat(4301), true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(loads(&deep(MAX_DEPTH), true).is_ok());
    assert_eq!(
        loads(&deep(MAX_DEPTH + 1), true).unwrap_err().kind,
        PyErrKind::RecursionError
    );
}

#[test]
fn json_raw_decode_matches_python() {
    let (v, end) = raw_decode(r#"{"a": 1} tail"#, 0, true).unwrap();
    assert_eq!((to_wire(&v), end), (json!({"a": 1}), 8));
    let (v, end) = raw_decode("x [1, 2]", 2, true).unwrap();
    assert_eq!((to_wire(&v), end), (json!([1, 2]), 8));
    assert_eq!(
        raw_decode(" [1]", 0, true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let control = "[\"a\u{1}\"]";
    assert_eq!(
        raw_decode(control, 0, true).unwrap_err().kind,
        PyErrKind::ValueError
    );
    let (v, end) = raw_decode(control, 0, false).unwrap();
    assert_eq!((to_wire(&v), end), (json!(["a\u{1}"]), 6));
}
```

Create `native/crates/omlx-parse/tests/golden_wire.rs` (every recorded Python input and transcript value survives the codec unchanged; 1,548 values are checked):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{from_wire, read_jsonl, to_wire};
use serde_json::Value;

const FILES: [&str; 21] = [
    "_coerce_param_value",
    "_gemma4_args_to_json_robust",
    "_json_value_end",
    "_marker_payloads",
    "_parse_attribute_function_tool_calls",
    "_parse_bracket_tool_calls",
    "_parse_gemma4_tool_call_fallback",
    "_parse_hermes_tool_calls",
    "_parse_namespaced_tool_calls",
    "_parse_xml_tool_calls",
    "_remap_tool_call_names",
    "_repair_json_value",
    "_serialize_tool_call_arguments",
    "_strip_marker_spans",
    "_wrap_naked_function_calls",
    "extract_tool_calls_with_thinking",
    "parse_qwen_tool_calls",
    "parse_tool_calls",
    "parse_tool_calls_with_thinking_fallback",
    "repair_parameter_open_tags",
    "sanitize_tool_call_markup",
];

fn round_trips(v: &Value) -> bool {
    to_wire(&from_wire(v)) == *v
}

#[test]
fn every_recorded_value_round_trips() {
    let mut checked = 0;
    for name in FILES {
        for rec in read_jsonl(&format!("tool_calls/{name}.jsonl")) {
            for (key, arg) in rec["args"].as_object().expect("args object") {
                if key != "tool_calls" && key != "tokenizer" {
                    assert!(round_trips(arg), "{name}.{key}: {arg}");
                    checked += 1;
                }
            }
            for entry in rec["native"]
                .as_array()
                .into_iter()
                .chain(rec["k2"].as_array())
                .flatten()
            {
                if let Some(result) = entry.get("result") {
                    assert!(round_trips(result), "{name} transcript: {result}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 1548);
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test py_core --test golden_wire`
Expected: compile errors, `unresolved import omlx_parse::py` (or `could not find py in omlx_parse`).

- [ ] **Step 3: Implement.** Replace `native/crates/omlx-parse/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Thinking and tool-call parsers and the stream filter.

pub mod py;
```

Create `native/crates/omlx-parse/src/py/mod.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python semantics the parsers depend on.

pub mod json;
pub mod num;
pub mod text;
pub mod value;

pub use value::{PyDict, PyInt, PyValue};

/// The Python exception classes the parse chain distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PyErrKind {
    ValueError,
    KeyError,
    TypeError,
    AttributeError,
    SyntaxError,
    RecursionError,
}

impl PyErrKind {
    const ALL: [PyErrKind; 6] = [
        PyErrKind::ValueError,
        PyErrKind::KeyError,
        PyErrKind::TypeError,
        PyErrKind::AttributeError,
        PyErrKind::SyntaxError,
        PyErrKind::RecursionError,
    ];

    /// The Python class name.
    pub fn name(self) -> &'static str {
        match self {
            PyErrKind::ValueError => "ValueError",
            PyErrKind::KeyError => "KeyError",
            PyErrKind::TypeError => "TypeError",
            PyErrKind::AttributeError => "AttributeError",
            PyErrKind::SyntaxError => "SyntaxError",
            PyErrKind::RecursionError => "RecursionError",
        }
    }

    /// The kind for a Python class name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// A Python exception: its class and message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}: {message}", kind.name())]
pub struct PyErr {
    pub kind: PyErrKind,
    pub message: String,
}

impl PyErr {
    /// An exception of `kind` with `message`.
    pub fn new(kind: PyErrKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}
```

Create `native/crates/omlx-parse/src/py/text.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python `str` character classes and code-point indexing.

/// Python `re` `\w` spelled for the Rust `regex` crate.
pub const RE_WORD: &str = r"[\p{L}\p{N}_]";
/// Python `re` `\s` spelled for the Rust `regex` crate.
pub const RE_SPACE: &str = r"[\s\x1c-\x1f]";

/// `str.isspace()` for one character; also Python `re` `\s`.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python `re` `\w` for one character.
pub fn is_word(c: char) -> bool {
    c == '_' || is_letter_or_number(c)
}

fn is_letter_or_number(c: char) -> bool {
    use std::sync::OnceLock;
    static RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^[\p{L}\p{N}]$").ok())
        .as_ref()
        .is_some_and(|re| {
            let mut buf = [0u8; 4];
            re.is_match(c.encode_utf8(&mut buf))
        })
}

/// `str.strip()`.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `str.lstrip()`.
pub fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `str.rstrip()`.
pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `len(s)`: the number of code points.
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Byte offset of code point index `chars`, or `s.len()` past the end.
pub fn char_to_byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// `s[:chars]`.
pub fn char_prefix(s: &str, chars: usize) -> &str {
    &s[..char_to_byte(s, chars)]
}
```

Create `native/crates/omlx-parse/src/py/value.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python values as the parsers see them.

use indexmap::IndexMap;

use super::{PyErr, PyErrKind};

/// A Python `int` of any size, kept as its canonical decimal text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PyInt(String);

impl PyInt {
    /// Parses ASCII digits with an optional leading `-` and normalises them.
    pub fn from_decimal(s: &str) -> Option<Self> {
        let (neg, digits) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Some(Self("0".to_string()));
        }
        Some(Self(if neg {
            format!("-{trimmed}")
        } else {
            trimmed.to_string()
        }))
    }

    /// The value of an `i64`.
    pub fn from_i64(v: i64) -> Self {
        Self(v.to_string())
    }

    /// Canonical decimal text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The value when it fits in an `i64`.
    pub fn to_i64(&self) -> Option<i64> {
        self.0.parse().ok()
    }

    /// Whether the value is zero.
    pub fn is_zero(&self) -> bool {
        self.0 == "0"
    }
}

/// A Python value.
#[derive(Clone, Debug, PartialEq)]
pub enum PyValue {
    None,
    Bool(bool),
    Int(PyInt),
    Float(f64),
    Str(String),
    List(Vec<PyValue>),
    Tuple(Vec<PyValue>),
    Dict(PyDict),
    /// A value of another type, known only by its type name.
    Opaque(String),
}

impl PyValue {
    /// `type(value).__name__`; opaque values report `object`.
    pub fn type_name(&self) -> &'static str {
        match self {
            PyValue::None => "NoneType",
            PyValue::Bool(_) => "bool",
            PyValue::Int(_) => "int",
            PyValue::Float(_) => "float",
            PyValue::Str(_) => "str",
            PyValue::List(_) => "list",
            PyValue::Tuple(_) => "tuple",
            PyValue::Dict(_) => "dict",
            PyValue::Opaque(_) => "object",
        }
    }

    /// The text of a `str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PyValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The mapping of a `dict`.
    pub fn as_dict(&self) -> Option<&PyDict> {
        match self {
            PyValue::Dict(d) => Some(d),
            _ => None,
        }
    }

    /// `bool(value)`.
    pub fn truthy(&self) -> bool {
        match self {
            PyValue::None => false,
            PyValue::Bool(b) => *b,
            PyValue::Int(i) => !i.is_zero(),
            PyValue::Float(x) => *x != 0.0,
            PyValue::Str(s) => !s.is_empty(),
            PyValue::List(v) | PyValue::Tuple(v) => !v.is_empty(),
            PyValue::Dict(d) => !d.is_empty(),
            PyValue::Opaque(_) => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    None,
    Num(String),
    Float(u64),
    Nan(usize),
    Str(String),
    Tuple(Vec<Key>),
}

/// A Python `dict`: insertion order, Python key equality (`1 == 1.0 == True`).
#[derive(Clone, Debug, Default)]
pub struct PyDict {
    map: IndexMap<Key, (PyValue, PyValue)>,
    nans: usize,
}

impl PartialEq for PyDict {
    fn eq(&self, other: &Self) -> bool {
        self.map.len() == other.map.len()
            && self
                .map
                .iter()
                .all(|(k, (_, v))| other.map.get(k).is_some_and(|(_, w)| v == w))
    }
}

impl PyDict {
    /// An empty dict.
    pub fn new() -> Self {
        Self::default()
    }

    fn key(&mut self, key: &PyValue) -> Result<Key, PyErr> {
        Ok(match key {
            PyValue::None => Key::None,
            PyValue::Bool(b) => Key::Num(if *b { "1" } else { "0" }.to_string()),
            PyValue::Int(i) => Key::Num(i.as_str().to_string()),
            PyValue::Float(x) if x.is_nan() => {
                self.nans += 1;
                Key::Nan(self.nans)
            }
            PyValue::Float(x) => integral_key(*x).unwrap_or(Key::Float(x.to_bits())),
            PyValue::Str(s) => Key::Str(s.clone()),
            PyValue::Tuple(items) => {
                let mut keys = Vec::with_capacity(items.len());
                for item in items {
                    keys.push(self.key(item)?);
                }
                Key::Tuple(keys)
            }
            other => {
                return Err(PyErr::new(
                    PyErrKind::TypeError,
                    format!("unhashable type: '{}'", other.type_name()),
                ));
            }
        })
    }

    fn lookup_key(&self, key: &PyValue) -> Option<Key> {
        let mut probe = PyDict {
            map: IndexMap::new(),
            nans: usize::MAX / 2,
        };
        probe.key(key).ok()
    }

    /// `d[key] = value`; the first key object and its position are kept.
    pub fn insert(&mut self, key: PyValue, value: PyValue) -> Result<(), PyErr> {
        let k = self.key(&key)?;
        match self.map.get_mut(&k) {
            Some(slot) => slot.1 = value,
            None => {
                self.map.insert(k, (key, value));
            }
        }
        Ok(())
    }

    /// `d.get(key)`.
    pub fn get(&self, key: &PyValue) -> Option<&PyValue> {
        let k = self.lookup_key(key)?;
        self.map.get(&k).map(|(_, v)| v)
    }

    /// `d.get("key")`.
    pub fn get_str(&self, key: &str) -> Option<&PyValue> {
        self.map.get(&Key::Str(key.to_string())).map(|(_, v)| v)
    }

    /// Items in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&PyValue, &PyValue)> {
        self.map.values().map(|(k, v)| (k, v))
    }

    /// `len(d)`.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `not d`.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

fn integral_key(x: f64) -> Option<Key> {
    // Integral floats below 2**127 compare equal to the int of the same value.
    if !x.is_finite() || x.fract() != 0.0 || x.abs() >= 1.7e38 {
        return None;
    }
    Some(Key::Num((x as i128).to_string()))
}
```

Create `native/crates/omlx-parse/src/py/num.rs` (the `ND_ZEROS` table is the 68 digit-zero code points of Unicode 15.0 `Nd`, generated with `unicodedata` on Python 3.12.3):

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python `int()`, `float()` and `repr(float)`.

use super::value::PyInt;
use super::{PyErr, PyErrKind};

const MAX_INT_DIGITS: usize = 4300;

// First code point (digit zero) of every run of ten Unicode `Nd` digits (Unicode 15.0).
const ND_ZEROS: [u32; 68] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66,
    0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90,
    0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
    0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650,
    0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16A60, 0x16AC0,
    0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E950,
    0x1FBF0,
];

/// The value of a Unicode decimal digit (`Nd`), as `int()` reads it.
pub fn decimal_digit(c: char) -> Option<u8> {
    let cp = u32::from(c);
    let idx = ND_ZEROS.partition_point(|&z| z <= cp).checked_sub(1)?;
    let offset = cp - ND_ZEROS[idx];
    (offset < 10).then_some(offset as u8)
}

/// `repr(x)` for a finite float.
pub fn float_repr(x: f64) -> String {
    let sci = format!("{x:e}");
    let (mantissa, _) = sci.split_once('e').unwrap_or((&sci, "0"));
    let ndigits = mantissa.chars().filter(char::is_ascii_digit).count();
    let sci = format!("{:.*e}", ndigits.saturating_sub(1), x);
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let point = exp + 1;
        let body = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else if point as usize >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(point as usize - digits.len()))
        } else {
            let (a, b) = digits.split_at(point as usize);
            format!("{a}.{b}")
        };
        format!("{sign}{body}")
    } else {
        let (first, rest) = digits.split_at(1);
        let frac = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{first}{frac}e{esign}{:02}", exp.abs())
    }
}

fn value_error(what: &str, s: &str) -> PyErr {
    PyErr::new(
        PyErrKind::ValueError,
        format!("invalid literal for {what}: {s:?}"),
    )
}

// Maps Nd digits to ASCII and removes single underscores between digits.
fn ascii_digits(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut prev_digit = false;
    let mut pending_underscore = false;
    for c in s.chars() {
        if c == '_' {
            if !prev_digit || pending_underscore {
                return None;
            }
            pending_underscore = true;
            continue;
        }
        let digit = decimal_digit(c);
        if pending_underscore && digit.is_none() {
            return None;
        }
        pending_underscore = false;
        match digit {
            Some(d) => {
                out.push(char::from(b'0' + d));
                prev_digit = true;
            }
            None => {
                out.push(c);
                prev_digit = false;
            }
        }
    }
    (!pending_underscore).then_some(out)
}

/// `int(s)` for a `str` argument.
pub fn parse_int(s: &str) -> Result<PyInt, PyErr> {
    let err = || value_error("int() with base 10", s);
    let body = s.trim_matches(char::is_whitespace);
    let (neg, rest) = match body.chars().next() {
        Some('-') => (true, &body[1..]),
        Some('+') => (false, &body[1..]),
        _ => (false, body),
    };
    let ascii = ascii_digits(rest).ok_or_else(err)?;
    if ascii.is_empty() || !ascii.bytes().all(|b| b.is_ascii_digit()) {
        return Err(err());
    }
    if ascii.len() > MAX_INT_DIGITS {
        return Err(PyErr::new(
            PyErrKind::ValueError,
            "Exceeds the limit (4300 digits) for integer string conversion",
        ));
    }
    let text = if neg { format!("-{ascii}") } else { ascii };
    PyInt::from_decimal(&text).ok_or_else(err)
}

/// `float(s)` for a `str` argument.
pub fn parse_float(s: &str) -> Result<f64, PyErr> {
    let err = || value_error("float()", s);
    let body = s.trim_matches(char::is_whitespace);
    let (neg, rest) = match body.chars().next() {
        Some('-') => (true, &body[1..]),
        Some('+') => (false, &body[1..]),
        _ => (false, body),
    };
    let lower = rest.to_ascii_lowercase();
    let special = match lower.as_str() {
        "inf" | "infinity" => Some(f64::INFINITY),
        "nan" => Some(f64::NAN),
        _ => None,
    };
    if let Some(v) = special {
        return Ok(if neg { -v } else { v });
    }
    let ascii = ascii_digits(rest).ok_or_else(err)?;
    if !is_decimal_literal(&ascii) {
        return Err(err());
    }
    let v: f64 = ascii.parse().map_err(|_| err())?;
    Ok(if neg { -v } else { v })
}

fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut mantissa_digits = i - int_start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        mantissa_digits += i - frac_start;
    }
    if mantissa_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == b.len()
}
```

Create `native/crates/omlx-parse/src/py/json.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python `json` module semantics: `loads`, `JSONDecoder.raw_decode` and `dumps`.

use super::num::{float_repr, parse_float, parse_int};
use super::{PyDict, PyErr, PyErrKind, PyValue};

/// Deepest array or object nesting Python 3.12 decodes from a shallow stack.
pub const MAX_DEPTH: usize = 9997;

fn decode_error(msg: &str, pos: usize) -> PyErr {
    PyErr::new(PyErrKind::ValueError, format!("{msg}: char {pos}"))
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_ws(s[i]) {
        i += 1;
    }
    i
}

/// `json.loads(s, strict=strict)`.
pub fn loads(s: &str, strict: bool) -> Result<PyValue, PyErr> {
    if s.starts_with('\u{feff}') {
        return Err(decode_error(
            "Unexpected UTF-8 BOM (decode using utf-8-sig)",
            0,
        ));
    }
    let start = skip_ws(s.as_bytes(), 0);
    let (value, end) = decode_at(s, start, strict)?;
    let end = skip_ws(s.as_bytes(), end);
    if end != s.len() {
        return Err(decode_error("Extra data", end));
    }
    Ok(value)
}

/// `json.JSONDecoder(strict=strict).raw_decode(s, start)` with byte offsets.
pub fn raw_decode(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    decode_at(s, start, strict)
}

enum Frame {
    List(Vec<PyValue>),
    Dict(PyDict, PyValue),
}

fn decode_at(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    let mut stack: Vec<Frame> = Vec::new();
    let mut i = start;
    loop {
        // Parse one value at i, or open a container.
        let mut value = match b.get(i) {
            Some(b'[') => {
                if stack.len() >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded while decoding a JSON array from a unicode string",
                    ));
                }
                i = skip_ws(b, i + 1);
                if b.get(i) == Some(&b']') {
                    i += 1;
                    Some(PyValue::List(Vec::new()))
                } else {
                    stack.push(Frame::List(Vec::new()));
                    None
                }
            }
            Some(b'{') => {
                if stack.len() >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded while decoding a JSON object from a unicode string",
                    ));
                }
                i = skip_ws(b, i + 1);
                if b.get(i) == Some(&b'}') {
                    i += 1;
                    Some(PyValue::Dict(PyDict::new()))
                } else {
                    let (key, next) = object_key(s, i, strict)?;
                    i = next;
                    stack.push(Frame::Dict(PyDict::new(), key));
                    None
                }
            }
            _ => {
                let (v, next) = scalar(s, i, strict)?;
                i = next;
                Some(v)
            }
        };
        // Close containers while a value is complete.
        while let Some(v) = value.take() {
            match stack.last_mut() {
                None => return Ok((v, i)),
                Some(Frame::List(items)) => {
                    items.push(v);
                    i = skip_ws(b, i);
                    match b.get(i) {
                        Some(b',') => i = skip_ws(b, i + 1),
                        Some(b']') => {
                            i += 1;
                            if let Some(Frame::List(items)) = stack.pop() {
                                value = Some(PyValue::List(items));
                            }
                        }
                        _ => return Err(decode_error("Expecting ',' delimiter", i)),
                    }
                }
                Some(Frame::Dict(dict, key)) => {
                    let key = std::mem::replace(key, PyValue::None);
                    dict.insert(key, v)?;
                    i = skip_ws(b, i);
                    match b.get(i) {
                        Some(b',') => {
                            i = skip_ws(b, i + 1);
                            let (k, next) = object_key(s, i, strict)?;
                            i = next;
                            if let Some(Frame::Dict(_, slot)) = stack.last_mut() {
                                *slot = k;
                            }
                        }
                        Some(b'}') => {
                            i += 1;
                            if let Some(Frame::Dict(dict, _)) = stack.pop() {
                                value = Some(PyValue::Dict(dict));
                            }
                        }
                        _ => return Err(decode_error("Expecting ',' delimiter", i)),
                    }
                }
            }
        }
    }
}

// Reads `"key" :` and leaves the index at the value (after whitespace).
fn object_key(s: &str, i: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    if b.get(i) != Some(&b'"') {
        return Err(decode_error(
            "Expecting property name enclosed in double quotes",
            i,
        ));
    }
    let (key, next) = string(s, i + 1, strict)?;
    let mut j = skip_ws(b, next);
    if b.get(j) != Some(&b':') {
        return Err(decode_error("Expecting ':' delimiter", j));
    }
    j = skip_ws(b, j + 1);
    Ok((PyValue::Str(key), j))
}

fn scalar(s: &str, i: usize, strict: bool) -> Result<(PyValue, usize), PyErr> {
    let b = s.as_bytes();
    let rest = &s[i.min(s.len())..];
    let word = |w: &str, v: PyValue| rest.starts_with(w).then(|| (v, i + w.len()));
    let found = match b.get(i) {
        Some(b'"') => {
            let (text, next) = string(s, i + 1, strict)?;
            return Ok((PyValue::Str(text), next));
        }
        Some(b'n') => word("null", PyValue::None),
        Some(b't') => word("true", PyValue::Bool(true)),
        Some(b'f') => word("false", PyValue::Bool(false)),
        Some(b'N') => word("NaN", PyValue::Float(f64::NAN)),
        Some(b'I') => word("Infinity", PyValue::Float(f64::INFINITY)),
        Some(b'-') if rest.starts_with("-Infinity") => {
            Some((PyValue::Float(f64::NEG_INFINITY), i + 9))
        }
        Some(c) if *c == b'-' || c.is_ascii_digit() => number(s, i)?,
        _ => None,
    };
    found.ok_or_else(|| decode_error("Expecting value", i))
}

fn number(s: &str, start: usize) -> Result<Option<(PyValue, usize)>, PyErr> {
    let b = s.as_bytes();
    let mut i = start;
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(c) if c.is_ascii_digit() => {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        _ => return Ok(None),
    }
    let mut is_float = false;
    if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        is_float = true;
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            is_float = true;
            i = j;
        }
    }
    let text = &s[start..i];
    let value = if is_float {
        PyValue::Float(parse_float(text)?)
    } else {
        PyValue::Int(parse_int(text)?)
    };
    Ok(Some((value, i)))
}

fn hex4(s: &str, i: usize) -> Option<u32> {
    let h = s.get(i..i + 4)?;
    if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

// Decodes a string body starting after the opening quote.
fn string(s: &str, start: usize, strict: bool) -> Result<(String, usize), PyErr> {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = start;
    loop {
        let run = i;
        while i < b.len() && b[i] != b'"' && b[i] != b'\\' && (!strict || b[i] >= 0x20) {
            i += 1;
        }
        out.push_str(&s[run..i]);
        match b.get(i) {
            None => {
                return Err(decode_error(
                    "Unterminated string starting at",
                    start.saturating_sub(1),
                ));
            }
            Some(b'"') => return Ok((out, i + 1)),
            Some(b'\\') => {
                let esc = b.get(i + 1).copied();
                i += 2;
                let c = match esc {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'/') => '/',
                    Some(b'b') => '\u{8}',
                    Some(b'f') => '\u{c}',
                    Some(b'n') => '\n',
                    Some(b'r') => '\r',
                    Some(b't') => '\t',
                    Some(b'u') => {
                        let hi = hex4(s, i)
                            .ok_or_else(|| decode_error("Invalid \\uXXXX escape", i - 1))?;
                        i += 4;
                        let mut cp = hi;
                        if (0xD800..0xDC00).contains(&hi)
                            && s.get(i..i + 2) == Some("\\u")
                            && let Some(lo) = hex4(s, i + 2)
                            && (0xDC00..0xE000).contains(&lo)
                        {
                            cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                            i += 6;
                        }
                        char::from_u32(cp).unwrap_or('\u{fffd}')
                    }
                    _ => return Err(decode_error("Invalid \\escape", i - 2)),
                };
                out.push(c);
            }
            Some(_) => return Err(decode_error("Invalid control character at", i)),
        }
    }
}

/// `json.dumps(v, ensure_ascii=False)`.
pub fn dumps(v: &PyValue) -> Result<String, PyErr> {
    enum Item<'a> {
        Value(&'a PyValue, usize),
        Raw(std::borrow::Cow<'static, str>),
    }
    let mut out = String::new();
    let mut stack = vec![Item::Value(v, 0)];
    while let Some(item) = stack.pop() {
        let (v, depth) = match item {
            Item::Raw(text) => {
                out.push_str(&text);
                continue;
            }
            Item::Value(v, depth) => (v, depth),
        };
        match v {
            PyValue::List(items) | PyValue::Tuple(items) => {
                if depth >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded",
                    ));
                }
                out.push('[');
                stack.push(Item::Raw("]".into()));
                for (n, x) in items.iter().enumerate().rev() {
                    stack.push(Item::Value(x, depth + 1));
                    if n > 0 {
                        stack.push(Item::Raw(", ".into()));
                    }
                }
            }
            PyValue::Dict(dict) => {
                if depth >= MAX_DEPTH {
                    return Err(PyErr::new(
                        PyErrKind::RecursionError,
                        "maximum recursion depth exceeded",
                    ));
                }
                out.push('{');
                let mut parts = Vec::with_capacity(dict.len());
                for (k, x) in dict.iter() {
                    parts.push((key_text(k)?, x));
                }
                stack.push(Item::Raw("}".into()));
                let mut pending: Vec<Item> = Vec::new();
                for (n, (key, x)) in parts.into_iter().enumerate() {
                    if n > 0 {
                        pending.push(Item::Raw(", ".into()));
                    }
                    let mut quoted = String::new();
                    push_quoted(&mut quoted, &key);
                    quoted.push_str(": ");
                    pending.push(Item::Raw(quoted.into()));
                    pending.push(Item::Value(x, depth + 1));
                }
                stack.extend(pending.into_iter().rev());
            }
            scalar => out.push_str(&scalar_text(scalar)?),
        }
    }
    Ok(out)
}

fn float_text(x: f64) -> String {
    if x.is_nan() {
        "NaN".to_string()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        float_repr(x)
    }
}

fn scalar_text(v: &PyValue) -> Result<String, PyErr> {
    Ok(match v {
        PyValue::None => "null".to_string(),
        PyValue::Bool(true) => "true".to_string(),
        PyValue::Bool(false) => "false".to_string(),
        PyValue::Int(i) => i.as_str().to_string(),
        PyValue::Float(x) => float_text(*x),
        PyValue::Str(s) => {
            let mut out = String::new();
            push_quoted(&mut out, s);
            out
        }
        PyValue::Opaque(name) => {
            return Err(PyErr::new(
                PyErrKind::TypeError,
                format!("Object of type {name} is not JSON serializable"),
            ));
        }
        PyValue::List(_) | PyValue::Tuple(_) | PyValue::Dict(_) => String::new(),
    })
}

fn key_text(k: &PyValue) -> Result<String, PyErr> {
    Ok(match k {
        PyValue::Str(s) => s.clone(),
        PyValue::Int(i) => i.as_str().to_string(),
        PyValue::Float(x) => float_text(*x),
        PyValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        PyValue::None => "null".to_string(),
        other => {
            let name = match other {
                PyValue::Opaque(n) => n.as_str(),
                o => o.type_name(),
            };
            return Err(PyErr::new(
                PyErrKind::TypeError,
                format!("keys must be str, int, float, bool or None, not {name}"),
            ));
        }
    })
}

fn push_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
```

- [ ] **Step 4: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test py_core --test golden_wire`
Expected: `golden_wire`: `test result: ok. 1 passed`; `py_core`: `test result: ok. 9 passed`.

- [ ] **Step 5: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 6: Commit.**

```bash
git add native/crates/omlx-parse/src native/crates/omlx-parse/tests
git commit -F - <<'MSG'
feat: add Python str, number and json semantics to omlx-parse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 3: Python expression subset

**Model:** opus
**Chain:** protocol-units
**Depends on:** 2

**Files:**
- Create: `native/crates/omlx-parse/src/py/expr.rs`
- Modify: `native/crates/omlx-parse/src/py/mod.rs` (add `pub mod expr;`)
- Create: `native/crates/omlx-parse/tests/py_expr.rs`

**Interfaces:**
- Consumes: `py::{PyValue, PyDict, PyInt, PyErr, PyErrKind}`, `py::num::{float_repr, parse_int}` (Task 2).
- Produces:

```rust
// src/py/expr.rs
/// A parsed Python expression (the subset `ast.parse(text, mode="eval")` produces for model output).
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Constant(PyValue),                       // None/True/False/int/float/complex(Opaque "complex")/str/bytes(Opaque "bytes")/Ellipsis(Opaque "ellipsis")
    Name(String),
    Attribute(Box<Expr>, String),
    Call { func: Box<Expr>, args: Vec<Expr>, keywords: Vec<Keyword> },
    List(Vec<Expr>), Tuple(Vec<Expr>), Set(Vec<Expr>),
    Dict(Vec<(Option<Expr>, Expr)>),         // None key = `**mapping`
    Starred(Box<Expr>),
    UnaryOp(UnaryOp, Box<Expr>),
    BinOp(Box<Expr>, BinOp, Box<Expr>),
    BoolOp(BoolOp, Vec<Expr>),
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    IfExp { test: Box<Expr>, body: Box<Expr>, orelse: Box<Expr> },
    Subscript(Box<Expr>, Box<Expr>),
    Slice(Option<Box<Expr>>, Option<Box<Expr>>, Option<Box<Expr>>),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Keyword { pub arg: Option<String>, pub value: Expr }   // arg None = `**kwargs`
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum UnaryOp { Not, Neg, Pos, Invert }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum BinOp { Add, Sub, Mult, MatMult, Div, FloorDiv, Mod, Pow, LShift, RShift, BitOr, BitXor, BitAnd }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum BoolOp { And, Or }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum CmpOp { Eq, NotEq, Lt, LtE, Gt, GtE, Is, IsNot, In, NotIn }

pub const MAX_BRACKET_DEPTH: usize = 200;   // tokenizer limit: 200 nested brackets parse, 201 is SyntaxError
pub const MAX_UNPARSE_DEPTH: usize = 330;   // deepest node nesting ast.unparse renders: a 331-term `1+...+1` chain renders, 332 is RecursionError

pub fn parse_eval(text: &str) -> Result<Expr, PyErr>;   // ast.parse(text, mode="eval").body; SyntaxError on failure
pub fn literal_eval_expr(e: &Expr) -> Result<PyValue, PyErr>;
pub fn literal_eval(text: &str) -> Result<PyValue, PyErr>; // ast.literal_eval(text) on a str (strips leading spaces/tabs first, like Python)
pub fn unparse(e: &Expr) -> Result<String, PyErr>;      // ast.unparse(e); RecursionError past MAX_UNPARSE_DEPTH
pub fn str_repr(s: &str) -> String;                     // repr(str)
```

**Amendment (ratified during execution):** `Expr` as built also has three leaf variants, `UStr(String)`, `Bytes(Vec<u8>)` and `Imaginary(f64)`, because `unparse` has to print the `u` prefix, the bytes content and the imaginary value, which `Constant(PyValue)` cannot hold. `literal_eval` still returns `Str`, `Opaque("bytes")` and `Opaque("complex")`. `Expr` implements an iterative `Drop`, so consumers match on `&Expr`.

**Semantics:**
- Tokens: Python 3.12 numbers (decimal with `_`, `0x`/`0o`/`0b`, floats, exponents, `j` imaginary), string literals with prefixes `r`, `u`, `b`, `rb`, `br` (case-insensitive) in single, double and triple quotes with all escapes (`\n`, `\t`, `\xhh`, `\uXXXX`, `\UXXXXXXXX`, `\N{...}` may be rejected as SyntaxError, octal), implicit concatenation of adjacent strings (`'a' 'b'` is `"ab"`; mixing bytes and str is SyntaxError), identifiers per `str.isidentifier` (approximate XID_Start/XID_Continue with `char::is_alphabetic`/`char::is_alphanumeric` plus `_`; rare combining marks are an accepted divergence), operators, and newlines inside brackets. f-strings, lambda, comprehensions, walrus, `await`, `yield` are SyntaxError (accepted divergence, recorded in INVENTORY.md).
- Precedence is Python's: `if-else` < `or` < `and` < `not` < comparisons < `|` < `^` < `&` < shifts < `+ -` < `* @ / // %` < unary `+ - ~` < `**` (right-assoc, binds tighter than unary on its left: `-2**2` is `-(2**2)`) < await/primary (calls, attributes, subscripts).
- Depth: more than `MAX_BRACKET_DEPTH` open brackets at once is SyntaxError (`too many nested parentheses`). The parser must use an explicit stack or bounded recursion so a 9,996-term `1+1+...` chain parses without overflowing the Rust stack (Python parses it). `unparse` counts node nesting depth and returns RecursionError when it exceeds `MAX_UNPARSE_DEPTH` (measured on Python 3.12.3 both at top level and inside `_parse_hermes_tool_calls`: 331 terms render, 332 raise); for other node kinds the exact Python threshold is an accepted divergence. `unparse` itself must not recurse deeper than `MAX_UNPARSE_DEPTH` Rust frames.
- `literal_eval_expr`: Constant, Tuple, List, Set (Opaque "set"), Dict (keys must be hashable: `{[1]: 2}` is TypeError; duplicate keys follow `PyDict`), unary `+`/`-` on a numeric Constant (`-(1)` is `-1`, `- -1` is ValueError because the operand is not a Constant), `Constant +/- Constant` only when left is int/float and right is complex (else ValueError), everything else ValueError `malformed node or string`. Complex and bytes values are `Opaque("complex")`/`Opaque("bytes")`.
- `unparse`: Python 3.12 `ast.unparse` output: minimal parentheses by precedence (`2 ** (-1)` keeps its parens, `--1` stays `--1`), strings with `repr` quoting (`str_repr`: prefer single quotes, switch to double quotes when the text has `'` and no `"`, escape `\\`, the chosen quote, `\n`, `\r`, `\t`, other non-printable chars as `\xhh`/`\uXXXX`/`\UXXXXXXXX`), `u'x'` keeps the `u` prefix, raw strings are re-quoted (`r'\d'` becomes `'\\d'`), ints in decimal (`0x1F` is `31`), floats by `float_repr` (`inf` as `1e309`), keyword arguments as `k=v`, `*a`, `**k`, `x and y or z`, `a if b else c`, tuples parenthesised except as subscripts.

- [ ] **Step 1: Write the failing tests.** Create `native/crates/omlx-parse/tests/py_expr.rs` (every expected value was produced by Python 3.12.3 `ast`):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::to_wire;
use omlx_parse::py::PyErrKind;
use omlx_parse::py::expr::{
    MAX_BRACKET_DEPTH, MAX_UNPARSE_DEPTH, literal_eval, parse_eval, str_repr, unparse,
};
use serde_json::json;

#[test]
fn literal_eval_matches_python() {
    let cases = [
        ("0x1F", json!(31)),
        ("1_000", json!(1000)),
        ("1e3", json!({"$float": "1000.0"})),
        ("2j", json!({"$opaque": "complex"})),
        ("1+2j", json!({"$opaque": "complex"})),
        ("b'abc'", json!({"$opaque": "bytes"})),
        ("{1, 2}", json!({"$opaque": "set"})),
        ("...", json!({"$opaque": "ellipsis"})),
        ("'a' 'b'", json!("ab")),
        ("-(1)", json!(-1)),
        (
            "(1, 'x', [None, True])",
            json!({"$tuple": [1, "x", [null, true]]}),
        ),
        ("{'a': 1, 'a': 2}", json!({"a": 2})),
        ("{1: 'a', True: 'b'}", json!({"$dict": [[1, "b"]]})),
        ("  [1]", json!([1])),
        ("'\\u00e9\\n'", json!("é\n")),
    ];
    for (text, want) in cases {
        assert_eq!(to_wire(&literal_eval(text).unwrap()), want, "{text}");
    }
    let errors = [
        ("- -1", PyErrKind::ValueError),
        ("1+1", PyErrKind::ValueError),
        ("x", PyErrKind::ValueError),
        ("{[1]: 2}", PyErrKind::TypeError),
        ("1 +", PyErrKind::SyntaxError),
        ("(1", PyErrKind::SyntaxError),
    ];
    for (text, kind) in errors {
        assert_eq!(literal_eval(text).unwrap_err().kind, kind, "{text}");
    }
}

#[test]
fn unparse_matches_python() {
    let cases = [
        ("1 + 1", "1 + 1"),
        ("2**-1", "2 ** (-1)"),
        ("--1", "--1"),
        ("u'x'", "u'x'"),
        (r"r'\d'", r"'\\d'"),
        ("0x1F", "31"),
        ("x and y or z", "x and y or z"),
        ("a if b else c", "a if b else c"),
        ("f(*a)", "f(*a)"),
        ("f(**k)", "f(**k)"),
        ("os.path.join('a', b=2)", "os.path.join('a', b=2)"),
        ("[1, (2, 3)]", "[1, (2, 3)]"),
        ("d['k'][1:2]", "d['k'][1:2]"),
        ("-2**2", "-2 ** 2"),
        ("1e400", "1e309"),
    ];
    for (text, want) in cases {
        assert_eq!(unparse(&parse_eval(text).unwrap()).unwrap(), want, "{text}");
    }
}

#[test]
fn str_repr_matches_python() {
    assert_eq!(str_repr("a"), "'a'");
    assert_eq!(str_repr("it's"), "\"it's\"");
    assert_eq!(str_repr("a'b\"c"), "'a\\'b\"c'");
    assert_eq!(str_repr("x\n\t\\é\u{7}"), "'x\\n\\t\\\\é\\x07'");
}

#[test]
fn hermes_depth_limits() {
    let nested = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    assert!(parse_eval(&nested(MAX_BRACKET_DEPTH)).is_ok());
    assert_eq!(
        parse_eval(&nested(MAX_BRACKET_DEPTH + 1)).unwrap_err().kind,
        PyErrKind::SyntaxError
    );
    let chain = |n: usize| vec!["1"; n].join("+");
    let long = parse_eval(&chain(9996)).unwrap();
    assert_eq!(unparse(&long).unwrap_err().kind, PyErrKind::RecursionError);
    assert_eq!(MAX_UNPARSE_DEPTH, 330);
    assert_eq!(
        unparse(&parse_eval(&chain(331)).unwrap()).unwrap().len(),
        331 * 4 - 3
    );
    assert_eq!(
        unparse(&parse_eval(&chain(332)).unwrap()).unwrap_err().kind,
        PyErrKind::RecursionError
    );
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test py_expr`
Expected: compile error, `unresolved import omlx_parse::py::expr`.

- [ ] **Step 2: Implement** `src/py/expr.rs` to the interface and semantics above (tokenizer, Pratt or precedence-climbing parser with an explicit depth counter, `literal_eval_expr`, `unparse` with a depth counter that returns `RecursionError` beyond `MAX_UNPARSE_DEPTH`). Add `pub mod expr;` to `src/py/mod.rs`. If the file passes 700 lines, split the tokenizer into `src/py/expr_lex.rs` (declare it in `py/mod.rs` as `pub(crate) mod expr_lex;`).

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test py_expr --test py_core`
Expected: `py_expr`: `test result: ok. 4 passed`; `py_core`: `test result: ok. 9 passed`.

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src/py native/crates/omlx-parse/tests/py_expr.rs
git commit -F - <<'MSG'
feat: add Python expression subset for literal_eval and unparse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 4: Thinking parser

**Model:** sonnet
**Chain:** protocol-units
**Depends on:** 2

**Files:**
- Modify: `native/crates/omlx-parse/src/lib.rs` (add `pub mod thinking;` after `pub mod py;`)
- Create: `native/crates/omlx-parse/src/thinking.rs`
- Create: `native/crates/omlx-parse/tests/golden_thinking.rs`

**Interfaces:**
- Consumes: `omlx_parse::py::text::{is_space, py_lstrip, py_rstrip, py_strip}` (Task 2); `tests/common::{arg, arg_str, check_records, read_jsonl}` (Task 2).
- Produces (`omlx_parse::thinking`, used by Task 10):

```rust
pub trait ThinkingTokenizer {
    fn attr(&self, name: &str) -> Option<&str>;          // "think_start" | "think_end" | "name_or_path"
    fn id_attr(&self, name: &str) -> Option<i64>;        // "think_start_id" | "think_end_id"
    fn token_id(&self, token: &str) -> Option<i64>;      // convert_tokens_to_ids, None for unknown/unk
    fn encode(&self, text: &str) -> Option<Vec<i64>>;    // encode(text, add_special_tokens=False)
}
pub struct TokenizerFacts { pub think_start: Option<String>, pub think_end: Option<String>, pub name_or_path: Option<String>,
    pub think_start_id: Option<i64>, pub think_end_id: Option<i64>,
    pub token_ids: HashMap<String, Option<i64>>, pub encodings: HashMap<String, Option<Vec<i64>>> }   // impl ThinkingTokenizer
pub fn normalize_think_tags(text: &str) -> String;
pub fn final_turn_start(tok: &dyn ThinkingTokenizer, prompt_token_ids: &[i64]) -> Option<usize>;
pub fn leading_thinking_only(tok: Option<&dyn ThinkingTokenizer>) -> bool;
pub fn prompt_opens_thinking(tok: Option<&dyn ThinkingTokenizer>, prompt: &str, prompt_token_ids: Option<&[i64]>) -> (bool, String);
pub struct ExtractOptions { pub truncated: bool, pub start_in_thinking: bool, pub leading_only: bool }   // Default = all false
pub fn extract_thinking(text: &str, opts: ExtractOptions) -> (String, String);   // (thinking, content)
pub struct ThinkingParser;
impl ThinkingParser {
    pub fn new(start_in_thinking: bool, leading_only: bool) -> Self;
    pub fn feed(&mut self, chunk: &str) -> (String, String);
    pub fn finish(&mut self, truncated: bool, has_tool_calls: bool) -> (String, String);
}
```

This ports `omlx/api/thinking.py` lines 18-520. `ThinkingBudgetProcessor` (line 522 on) is out of scope (ruling R4). The tokenizer is reached through the trait so the server can back it with a real tokenizer later; the goldens back it with `TokenizerFacts`, the answers the Python helpers got from the stub tokenizers (golden key `token_ids` maps a tag to its id or `null`, `encodings` lists `[text, ids-or-null]`).

- [ ] **Step 1: Write the failing tests.** Create `native/crates/omlx-parse/tests/golden_thinking.rs` (the last two tests pin Python whitespace and multibyte chunk boundaries; their expected values were printed by the Python reference):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records, read_jsonl};
use omlx_parse::thinking::{
    ExtractOptions, ThinkingParser, ThinkingTokenizer, TokenizerFacts, extract_thinking,
    final_turn_start, leading_thinking_only, normalize_think_tags, prompt_opens_thinking,
};
use serde_json::{Value, json};

fn ids(v: &Value) -> Vec<i64> {
    v.as_array()
        .expect("token ids are a list")
        .iter()
        .map(|x| x.as_i64().expect("token id is an int"))
        .collect()
}

fn facts(v: &Value) -> Option<TokenizerFacts> {
    if v.is_null() {
        return None;
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Some(TokenizerFacts {
        think_start: text("think_start"),
        think_end: text("think_end"),
        name_or_path: text("name_or_path"),
        think_start_id: v["think_start_id"].as_i64(),
        think_end_id: v["think_end_id"].as_i64(),
        token_ids: v["token_ids"]
            .as_object()
            .expect("token_ids object")
            .iter()
            .map(|(k, x)| (k.clone(), x.as_i64()))
            .collect(),
        encodings: v["encodings"]
            .as_array()
            .expect("encodings list")
            .iter()
            .map(|pair| {
                let text = pair[0].as_str().expect("encoded text").to_string();
                (text, (!pair[1].is_null()).then(|| ids(&pair[1])))
            })
            .collect(),
    })
}

fn flag(rec: &Value, name: &str) -> bool {
    arg(rec, name).as_bool().unwrap_or(false)
}

#[test]
fn normalize_think_tags_goldens() {
    check_records("thinking/normalize_think_tags.jsonl", 4, |rec| {
        Ok(json!(normalize_think_tags(arg_str(rec, "text"))))
    });
}

#[test]
fn extract_thinking_goldens() {
    check_records("thinking/extract_thinking.jsonl", 83, |rec| {
        let opts = ExtractOptions {
            truncated: flag(rec, "truncated"),
            start_in_thinking: flag(rec, "start_in_thinking"),
            leading_only: flag(rec, "leading_only"),
        };
        let (thinking, content) = extract_thinking(arg_str(rec, "text"), opts);
        Ok(json!([thinking, content]))
    });
}

#[test]
fn final_turn_start_goldens() {
    check_records("thinking/final_turn_start.jsonl", 8, |rec| {
        let tok = facts(arg(rec, "tokenizer")).expect("a tokenizer");
        Ok(json!(final_turn_start(
            &tok,
            &ids(arg(rec, "prompt_token_ids"))
        )))
    });
}

#[test]
fn leading_thinking_only_goldens() {
    check_records("thinking/leading_thinking_only.jsonl", 3, |rec| {
        let tok = facts(arg(rec, "tokenizer"));
        Ok(json!(leading_thinking_only(
            tok.as_ref().map(|t| t as &dyn ThinkingTokenizer)
        )))
    });
}

#[test]
fn prompt_opens_thinking_goldens() {
    check_records("thinking/prompt_opens_thinking.jsonl", 9, |rec| {
        let tok = facts(arg(rec, "tokenizer"));
        let prompt_ids = rec["args"].get("prompt_token_ids").map(ids);
        let (opens, tag) = prompt_opens_thinking(
            tok.as_ref().map(|t| t as &dyn ThinkingTokenizer),
            arg_str(rec, "prompt"),
            prompt_ids.as_deref(),
        );
        Ok(json!([opens, tag]))
    });
}

fn replay_parser(rel: &str, expected_len: usize) {
    let records = read_jsonl(rel);
    assert_eq!(records.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (n, rec) in records.iter().enumerate() {
        let start = rec["start_in_thinking"]
            .as_bool()
            .expect("start_in_thinking");
        let leading = rec["leading_only"].as_bool().expect("leading_only");
        let mut parser = ThinkingParser::new(start, leading);
        for (k, op) in rec["ops"].as_array().expect("ops").iter().enumerate() {
            let (thinking, content) = match op["op"].as_str() {
                Some("feed") => parser.feed(op["text"].as_str().expect("feed text")),
                Some("finish") => parser.finish(
                    op["truncated"].as_bool().expect("truncated"),
                    op["has_tool_calls"].as_bool().expect("has_tool_calls"),
                ),
                other => panic!("{rel}#{n}: unknown op {other:?}"),
            };
            if json!([thinking, content]) != op["out"] {
                failures.push(format!(
                    "{rel}#{n} op {k}: expected {} got [{thinking:?}, {content:?}]",
                    op["out"]
                ));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} sessions differ:\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
}

#[test]
fn parser_session_goldens() {
    replay_parser("thinking/parser_sessions.jsonl", 28);
}

#[test]
fn parser_chunking_goldens() {
    replay_parser("thinking/parser_chunkings.jsonl", 2016);
}

#[test]
fn python_whitespace_around_leading_think() {
    let opts = ExtractOptions {
        leading_only: true,
        ..ExtractOptions::default()
    };
    assert_eq!(
        extract_thinking(
            "\u{1c}\u{3000}<think> plan \u{1f}</think>\u{1d}answer\u{85}",
            opts
        ),
        ("plan".to_string(), "answer".to_string())
    );
    let mut parser = ThinkingParser::new(false, true);
    assert_eq!(
        parser.feed("\u{1c}<think>a</think>b"),
        ("a".to_string(), "\u{1c}b".to_string())
    );
}

#[test]
fn cjk_chunks_split_around_partial_tags() {
    let mut parser = ThinkingParser::new(false, false);
    assert_eq!(parser.feed("思考<thi"), (String::new(), "思考".to_string()));
    assert_eq!(
        parser.feed("nk>推理</th"),
        ("推理".to_string(), String::new())
    );
    assert_eq!(parser.feed("ink>答"), (String::new(), "答".to_string()));
    assert_eq!(parser.finish(false, false), (String::new(), String::new()));
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_thinking`
Expected: compile error, `unresolved import omlx_parse::thinking`.

- [ ] **Step 2: Implement.** Add `pub mod thinking;` to `native/crates/omlx-parse/src/lib.rs` directly after `pub mod py;`, and create `native/crates/omlx-parse/src/thinking.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Separation of `<think>...</think>` reasoning from content (`omlx/api/thinking.py`).

use std::collections::HashMap;

use crate::py::text::{is_space, py_lstrip, py_rstrip, py_strip};

const OPEN_TAG: &str = "<think>";
const CLOSE_TAG: &str = "</think>";
const MINIMAX_OPEN_TAG: &str = "<mm:think>";
const MINIMAX_CLOSE_TAG: &str = "</mm:think>";
const HY3_OPEN_TAG: &str = "<think:opensource>";
const HY3_CLOSE_TAG: &str = "</think:opensource>";
const TURN_START_TAGS: [&str; 4] = [
    "<|im_start|>",
    "<|start_header_id|>",
    "<start_of_turn>",
    "<\u{ff5c}Assistant\u{ff5c}>",
];

/// What the thinking helpers ask a tokenizer.
pub trait ThinkingTokenizer {
    /// A string attribute (`think_start`, `think_end`, `name_or_path`), `None` when absent.
    fn attr(&self, name: &str) -> Option<&str>;
    /// An integer attribute (`think_start_id`, `think_end_id`) as `int()` reads it.
    fn id_attr(&self, name: &str) -> Option<i64>;
    /// `convert_tokens_to_ids(token)`, `None` for an unknown token or an error.
    fn token_id(&self, token: &str) -> Option<i64>;
    /// `encode(text, add_special_tokens=False)`, `None` when encoding fails.
    fn encode(&self, text: &str) -> Option<Vec<i64>>;
}

/// A tokenizer recorded as data: the answers it gives for each string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenizerFacts {
    pub think_start: Option<String>,
    pub think_end: Option<String>,
    pub name_or_path: Option<String>,
    pub think_start_id: Option<i64>,
    pub think_end_id: Option<i64>,
    pub token_ids: HashMap<String, Option<i64>>,
    pub encodings: HashMap<String, Option<Vec<i64>>>,
}

impl ThinkingTokenizer for TokenizerFacts {
    fn attr(&self, name: &str) -> Option<&str> {
        match name {
            "think_start" => self.think_start.as_deref(),
            "think_end" => self.think_end.as_deref(),
            "name_or_path" => self.name_or_path.as_deref(),
            _ => None,
        }
    }

    fn id_attr(&self, name: &str) -> Option<i64> {
        match name {
            "think_start_id" => self.think_start_id,
            "think_end_id" => self.think_end_id,
            _ => None,
        }
    }

    fn token_id(&self, token: &str) -> Option<i64> {
        self.token_ids.get(token).copied().flatten()
    }

    fn encode(&self, text: &str) -> Option<Vec<i64>> {
        self.encodings.get(text).cloned().flatten()
    }
}

/// Rewrites MiniMax and HY3 think tags to `<think>` / `</think>`.
pub fn normalize_think_tags(text: &str) -> String {
    text.replace(MINIMAX_OPEN_TAG, OPEN_TAG)
        .replace(MINIMAX_CLOSE_TAG, CLOSE_TAG)
        .replace(HY3_OPEN_TAG, OPEN_TAG)
        .replace(HY3_CLOSE_TAG, CLOSE_TAG)
}

fn think_end_token_ids(tok: &dyn ThinkingTokenizer) -> Option<Vec<i64>> {
    if let Some(id) = tok.id_attr("think_end_id") {
        return Some(vec![id]);
    }
    let tag = match tok.attr("think_end") {
        Some(t) if !t.is_empty() => t,
        _ => CLOSE_TAG,
    };
    if let Some(ids) = tok.encode(tag).filter(|ids| !ids.is_empty()) {
        return Some(ids);
    }
    tok.token_id(CLOSE_TAG).map(|id| vec![id])
}

/// Index of the last chat turn marker in `prompt_token_ids`.
pub fn final_turn_start(tok: &dyn ThinkingTokenizer, prompt_token_ids: &[i64]) -> Option<usize> {
    let markers: Vec<i64> = TURN_START_TAGS
        .iter()
        .filter_map(|tag| tok.token_id(tag))
        .collect();
    if markers.is_empty() {
        return None;
    }
    prompt_token_ids.iter().rposition(|id| markers.contains(id))
}

/// Whether the model thinks only in one block at the start of its output.
pub fn leading_thinking_only(tok: Option<&dyn ThinkingTokenizer>) -> bool {
    let Some(tok) = tok else {
        return false;
    };
    if tok.attr("think_start") == Some(MINIMAX_OPEN_TAG) {
        return true;
    }
    tok.attr("name_or_path").is_some_and(|name| {
        let lower = name.to_lowercase();
        lower.contains("qwen3") || name.contains("Qwen3") || lower.contains("qwen4")
    })
}

/// Whether the engine would prepend the think tag for this prompt, and the tag.
pub fn prompt_opens_thinking(
    tok: Option<&dyn ThinkingTokenizer>,
    prompt: &str,
    prompt_token_ids: Option<&[i64]>,
) -> (bool, String) {
    let think_tag = tok
        .and_then(|t| t.attr("think_start"))
        .filter(|t| !t.is_empty())
        .unwrap_or(OPEN_TAG)
        .to_string();
    let Some(tok) = tok else {
        return (py_rstrip(prompt).ends_with(&think_tag), think_tag);
    };
    let Some(start_id) = tok
        .id_attr("think_start_id")
        .or_else(|| tok.token_id(&think_tag))
    else {
        return (false, think_tag);
    };
    let prompt_ids = match prompt_token_ids {
        Some(ids) => ids.to_vec(),
        None => tok.encode(prompt).unwrap_or_default(),
    };
    if prompt_ids.is_empty() || start_id == 0 {
        return (false, think_tag);
    }
    let tail_from = match final_turn_start(tok, &prompt_ids) {
        Some(i) => i,
        None => prompt_ids.len().saturating_sub(3),
    };
    let last_tokens = &prompt_ids[tail_from..];
    let Some(last_idx) = last_tokens.iter().rposition(|&id| id == start_id) else {
        return (false, think_tag);
    };
    let after_start = &last_tokens[last_idx + 1..];
    if !after_start.is_empty()
        && let Some(end_ids) = think_end_token_ids(tok)
        && after_start.contains(&end_ids[0])
    {
        return (false, think_tag);
    }
    (true, think_tag)
}

/// Options of `extract_thinking`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtractOptions {
    pub truncated: bool,
    pub start_in_thinking: bool,
    pub leading_only: bool,
}

/// Splits complete output into `(thinking, content)`.
pub fn extract_thinking(text: &str, opts: ExtractOptions) -> (String, String) {
    if text.is_empty() {
        return (String::new(), String::new());
    }
    let mut text = normalize_think_tags(text);
    if opts.start_in_thinking && !py_lstrip(&text).starts_with(OPEN_TAG) {
        text = format!("{OPEN_TAG}{text}");
    }
    if opts.leading_only {
        return extract_leading_thinking(&text, opts.truncated, opts.start_in_thinking);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut remaining = text.clone();
    while let Some(open) = remaining.find(OPEN_TAG) {
        let body_start = open + OPEN_TAG.len();
        let Some(rel) = remaining[body_start..].find(CLOSE_TAG) else {
            break;
        };
        let close = body_start + rel;
        parts.push(remaining[body_start..close].to_string());
        remaining = format!(
            "{}{}",
            &remaining[..open],
            &remaining[close + CLOSE_TAG.len()..]
        );
    }
    if opts.truncated
        && let Some((before, after)) = remaining.split_once(OPEN_TAG)
    {
        parts.push(after.to_string());
        remaining = before.to_string();
    }
    if !parts.is_empty() {
        return (
            py_strip(&parts.join("\n")).to_string(),
            py_strip(&remaining).to_string(),
        );
    }
    let has_open = text.contains(OPEN_TAG);
    let has_close = text.contains(CLOSE_TAG);
    if has_close
        && !has_open
        && let Some(close) = text.find(CLOSE_TAG)
    {
        return (
            py_strip(&text[..close]).to_string(),
            py_strip(&text[close + CLOSE_TAG.len()..]).to_string(),
        );
    }
    if has_open
        && !has_close
        && let Some(open) = text.find(OPEN_TAG)
    {
        let joined = format!("{}{}", &text[..open], &text[open + OPEN_TAG.len()..]);
        return (String::new(), py_strip(&joined).to_string());
    }
    (String::new(), text)
}

fn extract_leading_thinking(
    text: &str,
    truncated: bool,
    start_in_thinking: bool,
) -> (String, String) {
    let mut body = py_lstrip(text);
    if let Some(rest) = body.strip_prefix(OPEN_TAG) {
        body = rest;
    } else if let Some(rest) = body.strip_prefix(CLOSE_TAG) {
        return (String::new(), py_strip(rest).to_string());
    } else if !start_in_thinking {
        return (String::new(), text.to_string());
    }
    match body.find(CLOSE_TAG) {
        None if truncated => (py_strip(body).to_string(), String::new()),
        None => (String::new(), py_strip(body).to_string()),
        Some(end) => (
            py_strip(&body[..end]).to_string(),
            py_strip(&body[end + CLOSE_TAG.len()..]).to_string(),
        ),
    }
}

/// Streaming separator of thinking and content.
#[derive(Clone, Debug, Default)]
pub struct ThinkingParser {
    in_thinking: bool,
    buffer: String,
    leading_only: bool,
    tags_done: bool,
    text_seen: bool,
    close_seen: bool,
    thinking_accumulated: String,
    content_emitted: bool,
}

impl ThinkingParser {
    /// `ThinkingParser(start_in_thinking=..., leading_only=...)`.
    pub fn new(start_in_thinking: bool, leading_only: bool) -> Self {
        Self {
            in_thinking: start_in_thinking,
            leading_only,
            ..Self::default()
        }
    }

    /// Feeds a chunk and returns `(thinking_delta, content_delta)`.
    pub fn feed(&mut self, chunk: &str) -> (String, String) {
        if chunk.is_empty() {
            return (String::new(), String::new());
        }
        let text = std::mem::take(&mut self.buffer) + chunk;
        let mut thinking = String::new();
        let mut content = String::new();
        let mut i = 0;
        while i < text.len() {
            if self.tags_done {
                content.push_str(&text[i..]);
                break;
            }
            let rest = &text[i..];
            if rest.starts_with('<') {
                let can_open = !self.leading_only || !self.text_seen;
                if can_open && rest.starts_with(OPEN_TAG) {
                    self.in_thinking = true;
                    i += OPEN_TAG.len();
                    continue;
                }
                if can_open && rest.starts_with(HY3_OPEN_TAG) {
                    self.in_thinking = true;
                    i += HY3_OPEN_TAG.len();
                    continue;
                }
                if rest.starts_with(CLOSE_TAG) {
                    self.close_thinking();
                    i += CLOSE_TAG.len();
                    continue;
                }
                if rest.starts_with(HY3_CLOSE_TAG) {
                    self.close_thinking();
                    i += HY3_CLOSE_TAG.len();
                    continue;
                }
                if could_be_tag(rest) {
                    self.buffer = rest.to_string();
                    break;
                }
                self.text_seen = true;
                if self.in_thinking {
                    thinking.push('<');
                } else {
                    content.push('<');
                    if self.leading_only {
                        self.tags_done = true;
                    }
                }
                i += 1;
            } else {
                let Some(c) = rest.chars().next() else {
                    break;
                };
                if !is_space(c) {
                    self.text_seen = true;
                }
                if self.in_thinking {
                    thinking.push(c);
                } else {
                    content.push(c);
                    if self.leading_only && self.text_seen {
                        self.tags_done = true;
                    }
                }
                i += c.len_utf8();
            }
        }
        self.thinking_accumulated.push_str(&thinking);
        if !content.is_empty() {
            self.content_emitted = true;
        }
        (thinking, content)
    }

    fn close_thinking(&mut self) {
        self.in_thinking = false;
        self.close_seen = true;
        if self.leading_only {
            self.tags_done = true;
        }
    }

    /// Flushes the withheld partial tag and recovers an unclosed block as content.
    pub fn finish(&mut self, truncated: bool, has_tool_calls: bool) -> (String, String) {
        let partial = std::mem::take(&mut self.buffer);
        if !truncated
            && !has_tool_calls
            && self.in_thinking
            && !self.close_seen
            && !self.content_emitted
            && !self.thinking_accumulated.is_empty()
        {
            self.content_emitted = true;
            return (
                String::new(),
                format!("{}{partial}", self.thinking_accumulated),
            );
        }
        if partial.is_empty() {
            return (String::new(), String::new());
        }
        if self.in_thinking {
            self.thinking_accumulated.push_str(&partial);
            (partial, String::new())
        } else {
            self.content_emitted = true;
            (String::new(), partial)
        }
    }
}

// A proper prefix of one of the four tags; the tags are ASCII, so byte length is char length.
fn could_be_tag(text: &str) -> bool {
    text.len() < HY3_CLOSE_TAG.len()
        && [OPEN_TAG, CLOSE_TAG, HY3_OPEN_TAG, HY3_CLOSE_TAG]
            .iter()
            .any(|tag| text.len() < tag.len() && tag.starts_with(text))
}
```

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_thinking`
Expected: `test result: ok. 9 passed` (the chunking replay covers 2,016 recorded chunkings).

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src/lib.rs native/crates/omlx-parse/src/thinking.rs native/crates/omlx-parse/tests/golden_thinking.rs
git commit -F - <<'MSG'
feat: port the thinking parser to omlx-parse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 5: Tool-call types and argument coercion

**Model:** opus
**Chain:** protocol-units
**Depends on:** 3

**Files:**
- Modify: `native/crates/omlx-parse/src/lib.rs` (add `pub mod tools;` after `pub mod thinking;`)
- Create: `native/crates/omlx-parse/src/tools/mod.rs`, `native/crates/omlx-parse/src/tools/coerce.rs`
- Modify: `native/crates/omlx-parse/tests/common/mod.rs` (append the line `pub mod tools;`)
- Create: `native/crates/omlx-parse/tests/common/tools.rs`, `native/crates/omlx-parse/tests/golden_coerce.rs`

**Interfaces:**
- Consumes: `omlx_parse::py::{PyValue, PyDict, PyInt, PyErr, PyErrKind}`, `py::json::{loads, raw_decode, dumps}`, `py::num::{parse_int, parse_float}`, `py::text::{is_space, py_strip, RE_SPACE}` (Task 2); `py::expr::literal_eval(text: &str) -> Result<PyValue, PyErr>` (Task 3); `tests/common::{arg, arg_str, check_records, from_wire, to_wire}` (Task 2).
- Produces:

```rust
// omlx_parse::tools (complete code below)
pub struct ToolCall { pub name: String, pub arguments: String }
pub struct NativeParser { pub module: Option<String> }
pub struct TokenizerProfile { pub has_tool_calling: Option<bool>, pub tool_call_start: Option<String>, pub tool_call_end: Option<String>,
    pub chat_template: Option<String>, pub think_start: Option<String>, pub name_or_path: Option<String>, pub tool_parser: Option<NativeParser> }
pub trait ExternalParsers {
    fn native(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;     // tokenizer.tool_parser
    fn k2_groups(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;  // parse_tool_groups -> [cleaned, calls]
}
pub struct NoExternalParsers;                    // both methods: Err(ValueError)
pub type ParseResult = (String, Option<Vec<ToolCall>>);
pub struct ToolCallExtraction { pub cleaned_text: String, pub tool_calls: Option<Vec<ToolCall>>, pub cleaned_thinking: String,
    pub tool_calls_from_thinking: bool, pub parse_errors: Vec<String> }
pub fn extract_tool_names(tools: Option<&PyValue>) -> BTreeSet<String>;
pub fn opens_call(payload: &str, tools: Option<&PyValue>) -> bool;
pub fn is_mimo_tool_template(template: Option<&str>) -> bool;

// omlx_parse::tools::coerce (bodies written in this task)
pub fn serialize_tool_call_arguments(arguments: &PyValue) -> Result<String, PyErr>;
pub fn build_tool_call(name: &str, arguments: &PyValue) -> Option<ToolCall>;
pub fn tool_param_properties(func_name: &str, tools: Option<&PyValue>) -> PyDict;
pub fn is_container_type(ptype: &str) -> bool;
pub fn matches_union_type(value: &PyValue, types: &[PyValue]) -> Option<bool>;
pub fn repair_json_value(val: &str) -> Option<PyValue>;
pub fn coerce_param_value(val: &str, key: &str, props: &PyDict, func_name: &str) -> PyValue;

// tests/common/tools.rs (test harness, complete code below)
pub fn profile(w: &Value) -> Option<TokenizerProfile>;
pub struct Replay;  impl Replay { pub fn new(native: &Value, k2: &Value) -> Self; pub fn restart(&self); pub fn native_exhausted(&self) -> bool; }  // impl ExternalParsers, Send + Sync
pub fn call_to_wire(c: &ToolCall) -> Value;  pub fn calls_to_wire(calls: &Option<Vec<ToolCall>>) -> Value;  pub fn calls_from_wire(w: &Value) -> Vec<ToolCall>;
pub fn text_and_calls(result: &(String, Option<Vec<ToolCall>>)) -> Value;   // {"$tuple": [text, calls|null]}
pub fn tools_arg(rec: &Value) -> Option<PyValue>;
```

**Semantics of `tools::coerce` (port `omlx/api/tool_calling.py` lines 106-470; the goldens and the hand tests pin them):**
- `serialize_tool_call_arguments` (line 106): a `Dict` is `py::json::dumps` (errors propagate, so an `Opaque` value is `TypeError`); a `Str` that `loads(s, true)` decodes to a dict is re-dumped (a `ValueError` from loads means "not a dict", a `RecursionError` propagates); anything else is `"{}"`.
- `build_tool_call` (line 156): `Some(ToolCall)` with the serialized arguments, `None` when serialization returns any `PyErr`. Python additionally validates through pydantic `FunctionCall`; that validation accepts every string `dumps` produces, including `NaN`.
- `tool_param_properties` (line 215), `is_container_type` (line 208, `object`, `array`, `arr`, or a `dict`/`list` prefix), `merge_json_fragments` (private, line 234; whitespace between fragments is `is_space`, fragments are decoded with `raw_decode(val, pos, false)`), `repair_json_value` (line 274; the repaired text is parsed with `loads(text, false)`, any `PyErr` gives `None`).
- `matches_union_type` (line 318) reproduces jsonschema Draft 2020-12 `TYPE_CHECKER.is_type` without the jsonschema crate: `array` is `List` (a `Tuple` value counts as a list), `boolean` `Bool`, `integer` `Int` or a `Float` with zero fraction, `null` `None`, `number` `Int` or `Float`, `object` `Dict`, `string` `Str`; `Bool` is never `integer` or `number`. Entries are checked in order like Python's short-circuiting `any`: the first matching entry gives `Some(true)`; reaching an unknown name or a non-`Str` entry before any match gives `None` (Python's `UndefinedTypeCheck`/`TypeError`); no match gives `Some(false)`; an empty list is `None`.
- `coerce_param_value` (line 355) follows the Python branch order exactly. Where Python calls `val.strip()` use `py_strip`; `len(stripped) <= 5` counts chars; `int(val.strip())` is `parse_int`; for `num`/`float` types `parse_float` then "integral finite value becomes `Int`" (`int(num)` of `inf`/`nan` raises in Python, so those fall through to the JSON parse, which yields `Float(inf)` for `1e400` and `Float(nan)` for `NaN`); `ast.literal_eval` is `py::expr::literal_eval`, keeping only `Dict`, `List` and `Tuple` results (a tuple becomes a list). Every `except` in the Python source catches all of `ValueError`, `SyntaxError`, `RecursionError` (and `TypeError` for the literal-eval branch), which is every `PyErr` the Rust helpers return.
- Logging calls in the Python source are not ported.

- [ ] **Step 1: Add the tool types and the test harness.** Add `pub mod tools;` to `native/crates/omlx-parse/src/lib.rs` after `pub mod thinking;`. Create `native/crates/omlx-parse/src/tools/mod.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Tool-call parsing (`omlx/api/tool_calling.py`).

use std::collections::BTreeSet;

use regex::Regex;

use crate::py::{PyErr, PyErrKind, PyValue};

pub mod coerce;

/// A parsed tool call. The caller assigns the `call_...` id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub name: String,
    /// The arguments as a JSON object string.
    pub arguments: String,
}

/// The tokenizer's native tool parser, known by its Python module name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeParser {
    pub module: Option<String>,
}

/// The tokenizer attributes the tool-call code reads. `None` is an absent or `None` attribute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenizerProfile {
    pub has_tool_calling: Option<bool>,
    pub tool_call_start: Option<String>,
    pub tool_call_end: Option<String>,
    pub chat_template: Option<String>,
    pub think_start: Option<String>,
    pub name_or_path: Option<String>,
    pub tool_parser: Option<NativeParser>,
}

/// Parsers that stay outside this crate (ruling R5).
pub trait ExternalParsers {
    /// `tokenizer.tool_parser(text, tools)`: a dict or a list of dicts with `name` and `arguments`.
    fn native(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;
    /// `omlx.patches.k2_horizon.tool_parser.parse_tool_groups(text, tools)` as `[cleaned_text, calls]`.
    fn k2_groups(&self, text: &str, tools: Option<&PyValue>) -> Result<PyValue, PyErr>;
}

/// No external parsers: every call fails with `ValueError`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoExternalParsers;

impl ExternalParsers for NoExternalParsers {
    fn native(&self, _text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        Err(PyErr::new(PyErrKind::ValueError, "no native tool parser"))
    }

    fn k2_groups(&self, _text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        Err(PyErr::new(PyErrKind::ValueError, "no K2 group parser"))
    }
}

/// Text with the calls removed, and the calls (`None` when there are none).
pub type ParseResult = (String, Option<Vec<ToolCall>>);

/// Parsed tool calls plus sanitized reasoning text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallExtraction {
    pub cleaned_text: String,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub cleaned_thinking: String,
    pub tool_calls_from_thinking: bool,
    pub parse_errors: Vec<String>,
}

/// Function names of OpenAI-format tool definitions.
pub fn extract_tool_names(tools: Option<&PyValue>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(PyValue::List(items) | PyValue::Tuple(items)) = tools {
        for tool in items {
            if let Some(PyValue::Dict(func)) = tool.as_dict().and_then(|t| t.get_str("function"))
                && let Some(PyValue::Str(name)) = func.get_str("name")
                && !name.is_empty()
            {
                names.insert(name.clone());
            }
        }
    }
    names
}

/// Whether a payload starts like a call: a bracket, `call:`, or a declared tool name.
pub fn opens_call(payload: &str, tools: Option<&PyValue>) -> bool {
    let start = payload.trim_start_matches(crate::py::text::is_space);
    if start.starts_with(['<', '{', '[']) || start.starts_with("call:") {
        return true;
    }
    extract_tool_names(tools).iter().any(|name| {
        Regex::new(&format!(
            r"^{}{}*[(\[{{<:]",
            regex::escape(name),
            crate::py::text::RE_SPACE
        ))
        .is_ok_and(|re| re.is_match(start))
    })
}

/// Whether a chat template writes qwen3_coder calls with no newline (MiMo).
pub fn is_mimo_tool_template(template: Option<&str>) -> bool {
    template.is_some_and(|t| t.contains("<tool_call><function="))
}
```

Append `pub mod tools;` as the last line of `native/crates/omlx-parse/tests/common/mod.rs` and create `native/crates/omlx-parse/tests/common/tools.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use std::sync::Mutex;

use omlx_parse::py::{PyErr, PyErrKind, PyValue};
use omlx_parse::tools::{ExternalParsers, NativeParser, TokenizerProfile, ToolCall};
use serde_json::{Value, json};

use super::from_wire;

/// The recorded tokenizer, or `None` for a `null` tokenizer.
pub fn profile(w: &Value) -> Option<TokenizerProfile> {
    let map = w.as_object()?;
    let text = |k: &str| map.get(k).and_then(Value::as_str).map(str::to_string);
    Some(TokenizerProfile {
        has_tool_calling: map.get("has_tool_calling").and_then(Value::as_bool),
        tool_call_start: text("tool_call_start"),
        tool_call_end: text("tool_call_end"),
        chat_template: text("chat_template"),
        think_start: text("think_start"),
        name_or_path: text("name_or_path"),
        tool_parser: match map.get("tool_parser") {
            Some(Value::Object(p)) => Some(NativeParser {
                module: p.get("module").and_then(Value::as_str).map(str::to_string),
            }),
            _ => None,
        },
    })
}

/// Answers external parser calls from recorded transcripts, in call order.
pub struct Replay {
    native: Vec<Value>,
    k2: Vec<Value>,
    cursor: Mutex<(usize, usize)>,
}

impl Replay {
    pub fn new(native: &Value, k2: &Value) -> Self {
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        Self {
            native: list(native),
            k2: list(k2),
            cursor: Mutex::new((0, 0)),
        }
    }

    /// Starts both transcripts again from their first entry.
    pub fn restart(&self) {
        *self.cursor.lock().expect("cursor lock") = (0, 0);
    }

    /// Whether every recorded native call was made.
    pub fn native_exhausted(&self) -> bool {
        self.cursor.lock().expect("cursor lock").0 == self.native.len()
    }

    fn answer(entries: &[Value], index: usize, text: &str) -> Result<PyValue, PyErr> {
        let entry = entries
            .get(index)
            .unwrap_or_else(|| panic!("no transcript entry {index} for {text:?}"));
        assert_eq!(
            entry["text"].as_str(),
            Some(text),
            "external call {index} text matches the transcript"
        );
        if let Some(name) = entry.get("raises").and_then(Value::as_str) {
            let kind = PyErrKind::from_name(name).unwrap_or(PyErrKind::ValueError);
            return Err(PyErr::new(kind, "replayed"));
        }
        Ok(from_wire(&entry["result"]))
    }
}

impl ExternalParsers for Replay {
    fn native(&self, text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        let index = {
            let mut cursor = self.cursor.lock().expect("cursor lock");
            cursor.0 += 1;
            cursor.0 - 1
        };
        Self::answer(&self.native, index, text)
    }

    fn k2_groups(&self, text: &str, _tools: Option<&PyValue>) -> Result<PyValue, PyErr> {
        let index = {
            let mut cursor = self.cursor.lock().expect("cursor lock");
            cursor.1 += 1;
            cursor.1 - 1
        };
        Self::answer(&self.k2, index, text)
    }
}

pub fn call_to_wire(c: &ToolCall) -> Value {
    json!({"$call": [c.name, c.arguments]})
}

pub fn calls_to_wire(calls: &Option<Vec<ToolCall>>) -> Value {
    match calls {
        None => Value::Null,
        Some(list) => Value::Array(list.iter().map(call_to_wire).collect()),
    }
}

pub fn calls_from_wire(w: &Value) -> Vec<ToolCall> {
    w.as_array()
        .expect("tool_calls is a list")
        .iter()
        .map(|c| ToolCall {
            name: c["$call"][0].as_str().expect("call name").to_string(),
            arguments: c["$call"][1].as_str().expect("call arguments").to_string(),
        })
        .collect()
}

/// `(text, calls)` as the extractor encodes the tuple.
pub fn text_and_calls(result: &(String, Option<Vec<ToolCall>>)) -> Value {
    json!({"$tuple": [result.0, calls_to_wire(&result.1)]})
}

/// The `tools` argument, `None` when absent or `null`.
pub fn tools_arg(rec: &Value) -> Option<PyValue> {
    match rec["args"].get("tools") {
        None | Some(Value::Null) => None,
        Some(v) => Some(from_wire(v)),
    }
}
```

- [ ] **Step 2: Write the failing tests.** Create `native/crates/omlx-parse/tests/golden_coerce.rs` (the last two tests' expected values were printed by the Python reference):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records, from_wire, to_wire};
use omlx_parse::py::PyValue;
use omlx_parse::tools::coerce::{
    build_tool_call, coerce_param_value, repair_json_value, serialize_tool_call_arguments,
};
use serde_json::{Value, json};

fn props(rec: &Value) -> omlx_parse::py::PyDict {
    match from_wire(arg(rec, "props")) {
        PyValue::Dict(d) => d,
        other => panic!("props is a dict, got {other:?}"),
    }
}

#[test]
fn serialize_tool_call_arguments_goldens() {
    check_records(
        "tool_calls/_serialize_tool_call_arguments.jsonl",
        34,
        |rec| serialize_tool_call_arguments(&from_wire(arg(rec, "arguments"))).map(|s| json!(s)),
    );
}

#[test]
fn coerce_param_value_goldens() {
    check_records("tool_calls/_coerce_param_value.jsonl", 20, |rec| {
        Ok(to_wire(&coerce_param_value(
            arg_str(rec, "val"),
            arg_str(rec, "key"),
            &props(rec),
            arg_str(rec, "func_name"),
        )))
    });
}

#[test]
fn repair_json_value_goldens() {
    check_records("tool_calls/_repair_json_value.jsonl", 3, |rec| {
        Ok(repair_json_value(arg_str(rec, "val")).map_or(Value::Null, |v| to_wire(&v)))
    });
}

#[test]
fn coerce_numbers_like_python() {
    let props = match from_wire(&json!({
        "n": {"type": "number"},
        "i": {"type": "integer"},
        "s": {"type": "string"},
        "u": {"type": ["integer", "null"]}
    })) {
        PyValue::Dict(d) => d,
        _ => unreachable!(),
    };
    let cases = [
        ("n", "1e400", json!({"$float": "inf"})),
        ("n", "3.0", json!(3)),
        ("n", "2.5", json!({"$float": "2.5"})),
        ("n", "1_000", json!(1000)),
        ("i", "007", json!(7)),
        ("i", "3.0", json!({"$float": "3.0"})),
        ("i", "\u{663}", json!(3)),
        ("n", "NaN", json!({"$float": "nan"})),
        ("n", "-0.0", json!(0)),
        ("s", "\"SF\"", json!("SF")),
        ("u", "5", json!(5)),
        ("u", "\"x\"", json!("\"x\"")),
        (
            "i",
            "99999999999999999999999",
            json!({"$int": "99999999999999999999999"}),
        ),
    ];
    for (key, val, want) in cases {
        assert_eq!(
            to_wire(&coerce_param_value(val, key, &props, "f")),
            want,
            "{key} {val:?}"
        );
    }
}

#[test]
fn build_tool_call_drops_unserializable_arguments() {
    let call = build_tool_call("f", &from_wire(&json!({"a": [1, {"$float": "nan"}]}))).unwrap();
    assert_eq!(call.arguments, "{\"a\": [1, NaN]}");
    assert_eq!(
        build_tool_call("f", &from_wire(&json!([1, 2])))
            .unwrap()
            .arguments,
        "{}"
    );
    let opaque = from_wire(&json!({"a": {"$opaque": "object"}}));
    assert!(build_tool_call("f", &opaque).is_none());
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_coerce`
Expected: compile error, `could not find coerce in tools` (or `file not found for module coerce`).

- [ ] **Step 3: Implement `native/crates/omlx-parse/src/tools/coerce.rs`** with the seven functions of the Interfaces block and the semantics above. Private helpers (`merge_json_fragments`, `union_admits_boolean`, `union_keyword_types`) mirror lines 234, 333 and 340. The string, bool, container and int type sets are lines 202-205.

- [ ] **Step 4: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_coerce --test golden_thinking --test py_core --test golden_wire`
Expected: `golden_coerce`: `test result: ok. 5 passed`; the other three keep passing (9, 9 and 1).

- [ ] **Step 5: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 6: Commit.**

```bash
git add native/crates/omlx-parse/src/lib.rs native/crates/omlx-parse/src/tools native/crates/omlx-parse/tests/common native/crates/omlx-parse/tests/golden_coerce.rs
git commit -F - <<'MSG'
feat: add tool-call types and argument coercion to omlx-parse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 6: Spans, boundaries and tag repair

**Model:** opus
**Chain:** protocol-units
**Depends on:** 5

**Files:**
- Modify: `native/crates/omlx-parse/src/tools/mod.rs` (add `pub mod spans;` after `pub mod coerce;`)
- Create: `native/crates/omlx-parse/src/tools/spans.rs`
- Create: `native/crates/omlx-parse/tests/golden_spans.rs`

**Interfaces:**
- Consumes: `py::json::raw_decode(s: &str, start: usize, strict: bool) -> Result<(PyValue, usize), PyErr>`, `py::text::{is_space, py_strip, char_to_byte, RE_WORD, RE_SPACE}` (Task 2); `tests/common::{arg, arg_str, check_records}` (Task 2).
- Produces (`omlx_parse::tools::spans`; every offset is a byte offset into `text` unless the line says chars):

```rust
pub const XML_FUNCTION_OPEN: &str = "<function=";
pub const XML_FUNCTION_CLOSE: &str = "</function>";
pub const XML_PARAMETER_OPEN: &str = "<parameter=";
pub const XML_PARAMETER_CLOSE: &str = "</parameter>";
pub const XML_LOOSE_CLOSE_LOOKAHEAD: usize = 8;
pub const MAX_BOUNDARY_SCAN: usize = 262_144;                       // chars
pub struct XmlFunctionBoundary { pub loose_end: Option<usize>, pub scanned: usize, /* private state */ }
impl XmlFunctionBoundary {
    pub fn new(loose_lookahead: Option<usize>) -> Self;
    pub fn feed(&mut self, text: &str, start: usize) -> Option<usize>;
}
pub struct AttrOpen { pub start: usize, pub end: usize, pub kind: String, pub name: String }   // a `<function name="x">` / `<invoke name="x">` open tag
pub fn attr_function_open_at(text: &str, idx: usize) -> Option<AttrOpen>;      // _ATTR_FUNCTION_OPEN_RE.match(text, idx)
pub fn attr_element_open_search(text: &str, from: usize) -> Option<AttrOpen>;  // _ATTR_ELEMENT_OPEN_RE.search(text, from)
pub fn json_value_end(text: &str, start: usize) -> Option<usize>;              // chars in, chars out (the golden boundary)
pub fn json_value_end_bytes(text: &str, start: usize) -> Option<usize>;        // same rule on byte offsets
pub fn naked_function_end(text: &str, start: usize) -> Option<usize>;
pub fn wrap_naked_function_calls(text: &str) -> Option<String>;
pub fn skip_ws(text: &str, idx: usize) -> usize;                               // ASCII " \t\r\n" only
pub fn xml_function_payload_end(text: &str, payload_start: usize, end_marker: &str) -> Option<usize>;
pub fn xml_element_value_end(text: &str, start: usize, close_tag: &str, next_open: &str) -> usize;
pub fn repair_parameter_open_tags(text: &str) -> String;
pub fn iter_xml_parameters(params_text: &str) -> Vec<(String, String)>;
pub fn iter_attr_xml_parameters(params_text: &str) -> Vec<(String, String)>;
pub fn find_attr_function_span(text: &str, open: &AttrOpen) -> Option<(usize, usize, String)>;
pub fn find_marker_span_end(text: &str, payload_start: usize, end_marker: &str) -> Option<(usize, usize)>;
pub fn marker_spans(text: &str, start_marker: &str, end_marker: &str) -> Vec<(usize, usize, String)>;
pub fn marker_payloads(text: &str, start_marker: &str, end_marker: &str) -> Vec<String>;
pub fn strip_marker_spans(text: &str, start_marker: &str, end_marker: &str) -> String;
```

**Semantics (port `omlx/api/tool_calling.py` lines 485-958 function by function, same names without the leading underscore):**
- `XmlFunctionBoundary` (line 535) keeps tag-sized tails, so it stays linear across small chunks; `ch.isspace()` is `is_space`; the tails hold the last 12 chars (`len("</parameter>")`), counted in chars.
- `json_value_end` (line 492): skip `" \t\r\n"`, require `{` or `[`, return `None` when more than `MAX_BOUNDARY_SCAN` chars remain from that index (count chars, but skip the count when the remaining byte length is already within the bound, so repeated calls stay cheap), then `raw_decode(text, idx, false)`; any `PyErr` is `None`. `json_value_end_bytes` is the same on byte offsets; `json_value_end` converts its char index in and its result out.
- Regex translations (Python `re` on `str`): `\s` is `RE_SPACE`, `\w` is `RE_WORD`. `_QWEN_OPEN_RE` (line 631) is `<tool_call>|<function=[^\s>]+>`; `_XML_PARAMETER_OPEN_RE` (line 744) `<parameter=([\w.-]+)>`; `_ATTR_FUNCTION_OPEN_RE`/`_ATTR_ELEMENT_OPEN_RE` (lines 778, 780) `<(function)\s+name="([^"]+)"\s*>` and `<(function|invoke)\s+name="([^"]+)"\s*>`.
- `repair_parameter_open_tags` (line 753) replaces `<parameter=NAME` plus an optional `=` with `<parameter=NAME>` when, after `is_space` characters, the text ends or continues with `</parameter>` or `</function>` (the Python look-ahead `(?=\s*(?:</parameter>|</function>|$))`; NAME is greedy `[\w.-]+`, and backtracking can never produce another match because NAME characters are neither space nor `<`).
- `iter_attr_xml_parameters` (line 791) replaces `_ATTR_PARAM_RE` and its backreference with a scanner: at each `<param` or `<parameter` open (`<parameter` wins when `param` is not followed by `\s`), the element kind fixes the close tag `</param>` or `</parameter>`; first try a CDATA body (`\s*<![CDATA[`, the first `]]>` that is followed by `\s*` and the close tag, value verbatim), otherwise the text up to the first close tag (value `py_strip`ped); continue after the element; an open with no close is skipped and the search resumes one character later, as `finditer` does.
- Iteration functions return `Vec`s instead of Python generators; `marker_spans` is `_iter_marker_spans` (line 912).

- [ ] **Step 1: Write the failing tests.** Add `pub mod spans;` to `native/crates/omlx-parse/src/tools/mod.rs` after `pub mod coerce;`. Create `native/crates/omlx-parse/tests/golden_spans.rs` (expected values of the last two tests were printed by the Python reference; the 13 in the first is a char index):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records};
use omlx_parse::tools::spans::{
    MAX_BOUNDARY_SCAN, json_value_end, json_value_end_bytes, marker_payloads,
    repair_parameter_open_tags, strip_marker_spans, wrap_naked_function_calls,
};
use serde_json::{Value, json};

fn index(rec: &Value) -> usize {
    usize::try_from(arg(rec, "start").as_i64().expect("start is an int")).expect("start >= 0")
}

#[test]
fn json_value_end_goldens() {
    check_records("tool_calls/_json_value_end.jsonl", 20, |rec| {
        Ok(json!(json_value_end(arg_str(rec, "text"), index(rec))))
    });
}

#[test]
fn marker_payloads_goldens() {
    check_records("tool_calls/_marker_payloads.jsonl", 5, |rec| {
        Ok(json!(marker_payloads(
            arg_str(rec, "text"),
            arg_str(rec, "start_marker"),
            arg_str(rec, "end_marker")
        )))
    });
}

#[test]
fn strip_marker_spans_goldens() {
    check_records("tool_calls/_strip_marker_spans.jsonl", 3, |rec| {
        Ok(json!(strip_marker_spans(
            arg_str(rec, "text"),
            arg_str(rec, "start_marker"),
            arg_str(rec, "end_marker")
        )))
    });
}

#[test]
fn wrap_naked_function_calls_goldens() {
    check_records("tool_calls/_wrap_naked_function_calls.jsonl", 5, |rec| {
        Ok(json!(wrap_naked_function_calls(arg_str(rec, "text"))))
    });
}

#[test]
fn repair_parameter_open_tags_goldens() {
    check_records("tool_calls/repair_parameter_open_tags.jsonl", 3, |rec| {
        Ok(json!(repair_parameter_open_tags(arg_str(rec, "text"))))
    });
}

#[test]
fn json_value_end_counts_chars_not_bytes() {
    let text = "\u{6570}\u{636e} {\"\u{540d}\": \"\u{503c}\"} \u{5c3e}";
    assert_eq!(json_value_end(text, 2), Some(13));
    assert_eq!(json_value_end(text, 3), Some(13));
    let start = text.char_indices().nth(2).map(|(i, _)| i).unwrap();
    let end = json_value_end_bytes(text, start).unwrap();
    assert_eq!(&text[start..end], " {\"\u{540d}\": \"\u{503c}\"}");
}

#[test]
fn json_value_end_bound_is_262144_chars() {
    assert_eq!(MAX_BOUNDARY_SCAN, 262_144);
    let fits = format!("{{\"a\": \"{}\"}}", "x".repeat(MAX_BOUNDARY_SCAN - 9));
    assert_eq!(fits.len(), MAX_BOUNDARY_SCAN);
    assert_eq!(json_value_end(&fits, 0), Some(MAX_BOUNDARY_SCAN));
    assert_eq!(
        json_value_end(&format!(" {fits}"), 0),
        Some(MAX_BOUNDARY_SCAN + 1)
    );
    assert_eq!(json_value_end(&format!("{fits} "), 0), None);
    let wide = format!("{{\"a\": \"{}\"}}", "\u{e9}".repeat(MAX_BOUNDARY_SCAN - 9));
    assert_eq!(json_value_end(&wide, 0), Some(MAX_BOUNDARY_SCAN));
    let deep = "[".repeat(100_000);
    assert_eq!(json_value_end(&deep, 0), None);
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_spans`
Expected: compile error, `file not found for module spans`.

- [ ] **Step 2: Implement `native/crates/omlx-parse/src/tools/spans.rs`** to the interface and semantics above. Compile regexes once (`std::sync::LazyLock`); no `unwrap()` outside tests, so build them with `Regex::new(..).ok()` and treat a missing regex as no match, or use a hand scanner.

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_spans --test golden_coerce`
Expected: `golden_spans`: `test result: ok. 7 passed`; `golden_coerce`: `test result: ok. 5 passed`.

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src/tools native/crates/omlx-parse/tests/golden_spans.rs
git commit -F - <<'MSG'
feat: add tool-call span and boundary scanners to omlx-parse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 7: Dialect parsers

**Model:** opus
**Chain:** protocol-units
**Depends on:** 3, 5, 6

**Files:**
- Modify: `native/crates/omlx-parse/src/tools/mod.rs` (add `pub mod dialects;` after `pub mod spans;`)
- Create: `native/crates/omlx-parse/src/tools/dialects.rs`
- Create: `native/crates/omlx-parse/tests/golden_dialects.rs`

**Interfaces:**
- Consumes:
  - Task 2: `py::json::{loads, raw_decode}`, `py::text::{py_strip, is_space, RE_WORD, RE_SPACE}`, `py::{PyValue, PyDict, PyErr, PyErrKind}`.
  - Task 3: `py::expr::{Expr, Keyword, parse_eval(text: &str) -> Result<Expr, PyErr>, literal_eval_expr(e: &Expr) -> Result<PyValue, PyErr>, unparse(e: &Expr) -> Result<String, PyErr>}`.
  - Task 5: `tools::{ToolCall, ParseResult, extract_tool_names}`, `tools::coerce::{build_tool_call(name: &str, arguments: &PyValue) -> Option<ToolCall>, coerce_param_value(val: &str, key: &str, props: &PyDict, func_name: &str) -> PyValue, tool_param_properties(func_name: &str, tools: Option<&PyValue>) -> PyDict}`; `tests/common::tools::{text_and_calls, tools_arg}`.
  - Task 6: `tools::spans::{iter_xml_parameters, iter_attr_xml_parameters, attr_function_open_at, attr_element_open_search, find_attr_function_span, AttrOpen, marker_payloads, strip_marker_spans, repair_parameter_open_tags}`.
- Produces (`omlx_parse::tools::dialects`):

```rust
pub fn parse_xml_tool_calls(text: &str, tools: Option<&PyValue>) -> ParseResult;                        // line 959
pub fn parse_namespaced_tool_calls(text: &str, namespace: &str, tools: Option<&PyValue>) -> ParseResult; // line 1070
pub fn parse_attribute_function_tool_calls(text: &str, tools: Option<&PyValue>, bare_invoke: bool) -> ParseResult; // line 1118
pub fn parse_hermes_tool_calls(text: &str) -> ParseResult;                                              // line 1195
pub fn parse_bracket_tool_calls(text: &str) -> ParseResult;                                             // line 1295
```

**Semantics:** port `omlx/api/tool_calling.py` lines 959-1379. Points the goldens alone do not make obvious:
- Every `re` pattern is translated with Python semantics: `\s` is `RE_SPACE`, `\w` is `RE_WORD`, `.` without `re.DOTALL` excludes only `\n`, lazy `(.*?)` with a literal terminator becomes "up to the first terminator" (write it with `str::find`, not a regex). `re.sub(pattern, "", text)` with a lazy envelope pattern removes non-overlapping spans left to right.
- `parsed.get(...)` on a non-dict JSON value raises `AttributeError` in Python, which the parsers catch; in Rust a non-`Dict` decode takes the same fallback branch.
- Hermes (line 1195): a JSON object payload first; otherwise `parse_eval`; a `List` body yields its elements, any other body is one candidate; only `Call` candidates whose `func` is a `Name` (its id) or an `Attribute` (its `unparse`; a `RecursionError` skips the call) are kept. Keyword arguments with `arg: None` (`**kw`) are skipped. Each keyword value is `literal_eval_expr`, falling back to `unparse` text on any `PyErr`; when `unparse` also fails the whole call is dropped (see the test `hermes_drops_a_call_too_deep_to_render`). Calls whose arguments do not serialize are dropped by `build_tool_call`.
- `strip()` is `py_strip` everywhere. Logging is not ported.

- [ ] **Step 1: Write the failing tests.** Add `pub mod dialects;` to `native/crates/omlx-parse/src/tools/mod.rs` after `pub mod spans;`. Create `native/crates/omlx-parse/tests/golden_dialects.rs` (the 331/332-term boundary was measured with the Python reference, see Task 3):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{text_and_calls, tools_arg};
use common::{arg_str, check_records};
use omlx_parse::tools::dialects::{
    parse_attribute_function_tool_calls, parse_bracket_tool_calls, parse_hermes_tool_calls,
    parse_namespaced_tool_calls, parse_xml_tool_calls,
};

#[test]
fn xml_goldens() {
    check_records("tool_calls/_parse_xml_tool_calls.jsonl", 33, |rec| {
        let tools = tools_arg(rec);
        Ok(text_and_calls(&parse_xml_tool_calls(
            arg_str(rec, "text"),
            tools.as_ref(),
        )))
    });
}

#[test]
fn namespaced_goldens() {
    check_records("tool_calls/_parse_namespaced_tool_calls.jsonl", 3, |rec| {
        let tools = tools_arg(rec);
        Ok(text_and_calls(&parse_namespaced_tool_calls(
            arg_str(rec, "text"),
            arg_str(rec, "namespace"),
            tools.as_ref(),
        )))
    });
}

#[test]
fn attribute_function_goldens() {
    check_records(
        "tool_calls/_parse_attribute_function_tool_calls.jsonl",
        2,
        |rec| {
            let tools = tools_arg(rec);
            Ok(text_and_calls(&parse_attribute_function_tool_calls(
                arg_str(rec, "text"),
                tools.as_ref(),
                false,
            )))
        },
    );
}

#[test]
fn hermes_goldens() {
    check_records("tool_calls/_parse_hermes_tool_calls.jsonl", 2, |rec| {
        Ok(text_and_calls(&parse_hermes_tool_calls(arg_str(
            rec, "text",
        ))))
    });
}

#[test]
fn bracket_goldens() {
    check_records("tool_calls/_parse_bracket_tool_calls.jsonl", 6, |rec| {
        Ok(text_and_calls(&parse_bracket_tool_calls(arg_str(
            rec, "text",
        ))))
    });
}

#[test]
fn hermes_drops_a_call_too_deep_to_render() {
    let chain = |n: usize| vec!["1"; n].join("+");
    let wrap = |body: String| format!("<|tool_call_start|>[f(a={body})]<|tool_call_end|>");
    let (text, calls) = parse_hermes_tool_calls(&wrap(chain(331)));
    assert_eq!(text, "");
    let calls = calls.expect("a 331-term chain renders");
    assert_eq!(
        calls[0].arguments,
        format!("{{\"a\": \"{}\"}}", vec!["1"; 331].join(" + "))
    );
    let deep = wrap(chain(332));
    let (text, calls) = parse_hermes_tool_calls(&deep);
    assert_eq!(text, deep);
    assert_eq!(calls, None);
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_dialects`
Expected: compile error, `file not found for module dialects`.

- [ ] **Step 2: Implement `native/crates/omlx-parse/src/tools/dialects.rs`** with the five functions and the semantics above. Keep the file under 900 lines; a private helper per Python branch is fine.

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_dialects --test golden_spans --test golden_coerce --test py_expr`
Expected: `golden_dialects`: `test result: ok. 6 passed`; `golden_spans` 7, `golden_coerce` 5 and `py_expr` 4 keep passing.

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src/tools native/crates/omlx-parse/tests/golden_dialects.rs
git commit -F - <<'MSG'
feat: port the xml, namespaced, attribute, hermes and bracket dialects

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 8: Gemma4 arguments, name remap and K2 groups

**Model:** opus
**Chain:** protocol-units
**Depends on:** 5, 6

**Files:**
- Modify: `native/crates/omlx-parse/src/tools/mod.rs` (add `pub mod gemma4;` after `pub mod dialects;`)
- Create: `native/crates/omlx-parse/src/tools/gemma4.rs`
- Create: `native/crates/omlx-parse/tests/golden_gemma4.rs`

**Interfaces:**
- Consumes: Task 2 `py::json::{loads, dumps}`, `py::text::{is_space, py_strip}`, `py::{PyValue, PyDict, PyErr, PyErrKind}`; Task 5 `tools::{ToolCall, ParseResult, ExternalParsers, extract_tool_names}`, `tools::coerce::build_tool_call`, `tests/common::tools::{calls_from_wire, calls_to_wire, tools_arg}`; Task 6 `tools::spans::skip_ws`.
- Produces (`omlx_parse::tools::gemma4`):

```rust
pub const GEMMA4_STR_DELIM: &str = "<|\"|>";
pub const GEMMA4_MAX_ARGS_LEN: usize = 262_144;   // chars
pub const GEMMA4_MAX_DEPTH: usize = 64;
pub fn gemma4_args_to_json_robust(args_str: &str) -> Result<PyValue, PyErr>;    // line 1540; Ok is always a Dict
pub fn parse_gemma4_tool_call_fallback(text: &str) -> Result<PyValue, PyErr>;   // line 1897; Dict or List, ValueError when no call
pub fn remap_tool_call_names(tool_calls: &mut [ToolCall], tools: Option<&PyValue>); // line 1966, in place
pub fn parse_k2_tool_calls(text: &str, tools: Option<&PyValue>, external: &dyn ExternalParsers) -> ParseResult; // line 2009
```

**Semantics:** port `omlx/api/tool_calling.py` lines 1369-2029.
- `_Gemma4ArgsTooComplexError` is a `ValueError` whose message starts with the Python text; the orchestration in `gemma4_args_to_json_robust` (line 1540) distinguishes it from ordinary failures, so keep that distinction internally (a private error enum or a flag) and return `PyErrKind::ValueError` outward.
- The heads `_GEMMA4_CALL_HEAD` and `_GEMMA4_CALL_HEAD_PAREN` and the legacy parser use the third-party `regex` module: its `\w` and `\s` are Rust regex `\w` and `\s` (not `RE_WORD`/`RE_SPACE`). Patterns without look-around translate directly (Rust `regex` uses leftmost-first semantics like Python for alternation and lazy quantifiers); the look-behind `(?<=[{,])\s*(\w+)\s*:` of the legacy step 3 becomes a scanner that only matches right after `{` or `,`.
- Lengths and limits (`GEMMA4_MAX_ARGS_LEN`, the span scan `limit`) count chars.
- `parse_k2_tool_calls` calls `external.k2_groups(text, tools)`; the result is `[cleaned_text, calls]` where each call is a dict with `name` and `arguments`. Any `PyErr`, a malformed result, or a call that `build_tool_call` drops returns `(text.to_string(), None)`. An empty call list gives `(cleaned_text, None)`.
- `remap_tool_call_names` rewrites `name` in place exactly as line 1966 does (namespaced names such as `google:mcp:text_generation:create-pdf-file` map to a declared tool name).

- [ ] **Step 1: Write the failing tests.** Add `pub mod gemma4;` to `native/crates/omlx-parse/src/tools/mod.rs` after `pub mod dialects;`. Create `native/crates/omlx-parse/tests/golden_gemma4.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{calls_from_wire, calls_to_wire, tools_arg};
use common::{arg, arg_str, check_records, read_jsonl, to_wire};
use omlx_parse::tools::gemma4::{
    gemma4_args_to_json_robust, parse_gemma4_tool_call_fallback, remap_tool_call_names,
};

#[test]
fn args_to_json_robust_goldens() {
    check_records("tool_calls/_gemma4_args_to_json_robust.jsonl", 24, |rec| {
        gemma4_args_to_json_robust(arg_str(rec, "args_str")).map(|v| to_wire(&v))
    });
}

#[test]
fn fallback_goldens() {
    check_records(
        "tool_calls/_parse_gemma4_tool_call_fallback.jsonl",
        32,
        |rec| parse_gemma4_tool_call_fallback(arg_str(rec, "text")).map(|v| to_wire(&v)),
    );
    let raising = read_jsonl("tool_calls/_parse_gemma4_tool_call_fallback.jsonl")
        .iter()
        .filter(|rec| rec.get("raises").is_some())
        .count();
    assert_eq!(raising, 5);
}

#[test]
fn remap_tool_call_names_goldens() {
    let records = read_jsonl("tool_calls/_remap_tool_call_names.jsonl");
    assert_eq!(records.len(), 8);
    for (n, rec) in records.iter().enumerate() {
        let mut calls = calls_from_wire(arg(rec, "tool_calls"));
        remap_tool_call_names(&mut calls, tools_arg(rec).as_ref());
        assert_eq!(
            calls_to_wire(&Some(calls)),
            rec["tool_calls_after"],
            "record {n}"
        );
    }
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_gemma4`
Expected: compile error, `file not found for module gemma4`.

- [ ] **Step 2: Implement `native/crates/omlx-parse/src/tools/gemma4.rs`** to the interface and semantics above (`_squote_close_positions`, `_scan_gemma4_args_span`, `_gemma4_transcode_to_json` and `_gemma4_args_to_json_legacy` become private functions of the same names without the underscore). Iterative scanning only; the depth bound is `GEMMA4_MAX_DEPTH`.

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_gemma4 --test golden_dialects`
Expected: `golden_gemma4`: `test result: ok. 3 passed`; `golden_dialects`: 6 passed.

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src/tools native/crates/omlx-parse/tests/golden_gemma4.rs
git commit -F - <<'MSG'
feat: port Gemma4 argument parsing, name remap and K2 groups

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 9: Tool-call stream filter

**Model:** opus
**Chain:** protocol-units
**Depends on:** 5, 6, 8

**Files:**
- Modify: `native/crates/omlx-parse/src/lib.rs` (add `pub mod stream_filter;` after `pub mod py;`, keeping the list alphabetical: `py`, `stream_filter`, `thinking`, `tools`)
- Create: `native/crates/omlx-parse/src/stream_filter.rs` (split into `src/stream_filter/mod.rs` plus private submodules if it passes 900 lines)
- Create: `native/crates/omlx-parse/tests/golden_stream_filter.rs`

**Interfaces:**
- Consumes: Task 2 `py::text::{is_space, char_len, char_prefix, RE_WORD, RE_SPACE}`; Task 5 `tools::{TokenizerProfile, ExternalParsers, NoExternalParsers, is_mimo_tool_template, extract_tool_names}`, `tests/common::tools::{Replay, profile}` (`Replay::restart(&self)` starts both transcripts over; `Replay` is `Send + Sync`); Task 6 `tools::spans::{XmlFunctionBoundary, json_value_end_bytes, naked_function_end, skip_ws, xml_function_payload_end, find_marker_span_end, attr_function_open_at, attr_element_open_search, XML_FUNCTION_OPEN, XML_FUNCTION_CLOSE}`; Task 8 `tools::gemma4::{parse_k2_tool_calls(text: &str, tools: Option<&PyValue>, external: &dyn ExternalParsers) -> ParseResult, GEMMA4_MAX_ARGS_LEN}`.
- Produces (`omlx_parse::stream_filter`; Task 10 uses `new` and `find_start_envelope`):

```rust
pub enum SegmentKind { Content, Envelope }
impl SegmentKind { pub fn as_str(&self) -> &'static str; }          // "content" | "envelope"
pub struct StreamSegment { pub kind: SegmentKind, pub text: String }
pub struct FilterOptions { pub tool_names: BTreeSet<String>, pub consume_dsml_separator: bool, pub capture_ordered_segments: bool }
pub struct ToolCallStreamFilter;
impl ToolCallStreamFilter {
    pub fn new(tokenizer: Option<&TokenizerProfile>, options: FilterOptions, external: Arc<dyn ExternalParsers + Send + Sync>) -> Self;
    pub fn active(&self) -> bool;
    pub fn feed(&mut self, text: &str) -> String;
    pub fn finish(&mut self) -> String;
    pub fn take_recovery_candidate(&mut self) -> String;
    pub fn recovery_candidate_is_payload(&self) -> bool;
    pub fn take_completed_envelopes(&mut self) -> Vec<String>;
    pub fn take_ordered_segments(&mut self) -> Vec<StreamSegment>;
    pub fn completed_envelope_overflowed(&self) -> bool;
    pub fn envelope_open(&self) -> bool;
    pub fn call_markup_seen(&self) -> bool;
    /// `_find_start_envelope(text, start)`: (index, consume_len, close marker to wait for); byte offsets.
    pub fn find_start_envelope(&self, text: &str, start: usize) -> Option<(usize, usize, Option<String>)>;
}
```

**Semantics:** port `ToolCallStreamFilter` and `ToolCallStreamSegment` (`omlx/api/tool_calling.py` lines 2689-3868) method by method; private methods keep their Python names without the leading underscore.
- Python passes `tools` and derives the registered names (line 2753); here the caller passes the names. The golden sessions record `tool_names` already derived. `getattr(tokenizer, "tool_call_start", None)` is `tokenizer.and_then(|t| t.tool_call_start.as_deref())`; `None` becomes `""` exactly as line 2739 does, and an explicit `""` end marker is kept (the `[TOOL_CALLS]` sessions depend on it).
- `_parse_k2_tool_calls(raw)` (no tools) is `parse_k2_tool_calls(raw, None, &*self.external)`.
- All length arithmetic that Python does on `str` counts chars: `_partial_prefix_len`, `_partial_suffix_len`, `marker[:n]`, `_COMPLETED_ENVELOPE_MAX_COUNT = 16`, `_COMPLETED_ENVELOPE_MAX_BYTES = 2 * 1024 * 1024` (despite its name Python adds `len(completed)`, so the budget counts chars), the cap `max(128, 512, longest_tool_name + 64)` of `_partial_suffix_len`. Keep internal positions as byte offsets and never slice inside a char: a withheld partial marker may end in the middle of `｜` only as whole chars of the incoming text.
- The buffer must stay linear: positions found by searching restart from the last scanned offset as in Python (the JSON scan state of `_advance_json_scan`, the `cache` of `_find_start_envelope`), so a long unterminated envelope is not rescanned per chunk (test `long_unterminated_envelope_is_linear`).
- `re` patterns of `__init__` (`_namespaced_open_re`, `_bracket_call_re`) translate with `RE_WORD`/`RE_SPACE`; the bracket pattern's lazy `({.*?})` with DOTALL is `(?s)` in Rust.

- [ ] **Step 1: Write the failing tests.** Create `native/crates/omlx-parse/tests/golden_stream_filter.rs` (the last three tests' expected outputs were printed by the Python reference):

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::read_jsonl;
use common::tools::{Replay, profile};
use omlx_parse::stream_filter::{FilterOptions, ToolCallStreamFilter};
use omlx_parse::tools::{NoExternalParsers, TokenizerProfile};
use serde_json::{Value, json};

fn build(session: &Value, replay: Arc<Replay>) -> ToolCallStreamFilter {
    let tool_names: BTreeSet<String> = session["tool_names"]
        .as_array()
        .expect("tool_names")
        .iter()
        .map(|n| n.as_str().expect("tool name").to_string())
        .collect();
    let options = FilterOptions {
        tool_names,
        consume_dsml_separator: session["consume_dsml_separator"].as_bool().expect("flag"),
        capture_ordered_segments: session["capture_ordered_segments"].as_bool().expect("flag"),
    };
    ToolCallStreamFilter::new(profile(&session["tokenizer"]).as_ref(), options, replay)
}

fn run_op(filter: &mut ToolCallStreamFilter, op: &Value) -> Value {
    match op["op"].as_str().expect("op name") {
        "feed" => json!(filter.feed(op["text"].as_str().expect("feed text"))),
        "finish" => json!(filter.finish()),
        "take_recovery_candidate" => json!(filter.take_recovery_candidate()),
        "recovery_candidate_is_payload" => json!(filter.recovery_candidate_is_payload()),
        "take_completed_envelopes" => json!(filter.take_completed_envelopes()),
        "take_ordered_segments" => Value::Array(
            filter
                .take_ordered_segments()
                .iter()
                .map(|s| json!([s.kind.as_str(), s.text]))
                .collect(),
        ),
        "completed_envelope_overflowed" => json!(filter.completed_envelope_overflowed()),
        "envelope_open" => json!(filter.envelope_open()),
        "call_markup_seen" => json!(filter.call_markup_seen()),
        other => panic!("unknown op {other}"),
    }
}

fn replay_sessions(rel: &str, expected_len: usize) {
    let sessions = read_jsonl(rel);
    assert_eq!(sessions.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (n, session) in sessions.iter().enumerate() {
        let replay = Arc::new(Replay::new(&Value::Null, &session["k2"]));
        let mut filter = build(session, Arc::clone(&replay));
        for (k, op) in session["ops"].as_array().expect("ops").iter().enumerate() {
            replay.restart();
            let got = run_op(&mut filter, op);
            if got != op["out"] {
                failures.push(format!(
                    "{rel}#{n} op {k} {}: expected {} got {got}",
                    op["op"], op["out"]
                ));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} sessions differ:\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
}

#[test]
fn session_goldens() {
    replay_sessions("stream_filter/sessions.jsonl", 305);
}

#[test]
fn chunking_goldens() {
    replay_sessions("stream_filter/chunkings.jsonl", 2079);
}

fn filter(start: &str, end: &str) -> ToolCallStreamFilter {
    let tok = TokenizerProfile {
        tool_call_start: Some(start.to_string()),
        tool_call_end: Some(end.to_string()),
        ..TokenizerProfile::default()
    };
    let options = FilterOptions {
        tool_names: BTreeSet::new(),
        consume_dsml_separator: true,
        capture_ordered_segments: false,
    };
    ToolCallStreamFilter::new(Some(&tok), options, Arc::new(NoExternalParsers))
}

#[test]
fn dsml_marker_split_inside_a_multibyte_char() {
    let mut f = filter(
        "<\u{ff5c}DSML\u{ff5c}tool_calls>",
        "</\u{ff5c}DSML\u{ff5c}tool_calls>",
    );
    let chunks = [
        "\u{7b54}\u{6848}\u{662f}",
        "<\u{ff5c}DS",
        "ML\u{ff5c}tool_calls>",
        "<\u{ff5c}DSML\u{ff5c}invoke name=\"f\">",
        "</\u{ff5c}DSML\u{ff5c}invoke>",
        "</\u{ff5c}DSML\u{ff5c}tool_calls>",
        "\u{5b8c}",
    ];
    let out: Vec<String> = chunks.iter().map(|c| f.feed(c)).collect();
    assert_eq!(
        out,
        ["\u{7b54}\u{6848}\u{662f}", "", "", "", "", "", "\u{5b8c}"]
    );
    assert_eq!(f.finish(), "");
}

#[test]
fn cjk_prose_before_a_partial_marker() {
    let mut f = filter("<tool_call>", "</tool_call>");
    assert_eq!(
        f.feed("\u{4e2d}\u{6587}\u{8bf4}\u{660e}<tool_"),
        "\u{4e2d}\u{6587}\u{8bf4}\u{660e}"
    );
    assert_eq!(
        f.feed("call>{\"name\": \"f\", \"arguments\": {}}</tool_call>\u{540e}"),
        "\u{540e}"
    );
    assert_eq!(f.finish(), "");
}

#[test]
fn long_unterminated_envelope_is_linear() {
    let mut f = filter("<tool_call>", "</tool_call>");
    assert_eq!(f.feed("<tool_call>"), "");
    assert_eq!(f.feed("{\"a\": \""), "");
    let chunk = "x".repeat(64);
    for _ in 0..3999 {
        assert_eq!(f.feed(&chunk), "");
    }
    assert_eq!(f.finish(), "");
    assert!(!f.envelope_open());
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_stream_filter`
Expected: compile error, `unresolved import omlx_parse::stream_filter`.

- [ ] **Step 2: Implement** `stream_filter` to the interface and semantics above and add `pub mod stream_filter;` to `src/lib.rs`.

- [ ] **Step 3: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_stream_filter`
Expected: `test result: ok. 5 passed` (`session_goldens` replays 305 sessions, `chunking_goldens` 2,079 random chunkings).

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit.**

```bash
git add native/crates/omlx-parse/src native/crates/omlx-parse/tests/golden_stream_filter.rs
git commit -F - <<'MSG'
feat: port ToolCallStreamFilter to omlx-parse

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 10: Public parse entry points

**Model:** opus
**Chain:** protocol-units
**Depends on:** 4, 5, 6, 7, 8, 9

**Files:**
- Modify: `native/crates/omlx-parse/Cargo.toml` (add `jsonschema.workspace = true` under `[dependencies]`, keeping the list alphabetical)
- Modify: `native/crates/omlx-parse/src/tools/mod.rs` (add `pub mod parse;` after `pub mod gemma4;`)
- Create: `native/crates/omlx-parse/src/tools/parse.rs`
- Create: `native/crates/omlx-parse/tests/golden_parse.rs`
- Modify: `native/crates/omlx-parse/INVENTORY.md` (one line under "Accepted divergences")

**Interfaces:**
- Consumes: everything earlier tasks produced, in particular Task 4 `thinking::{extract_thinking, ExtractOptions, leading_thinking_only, ThinkingTokenizer}`, Task 5 `tools::{TokenizerProfile, ToolCall, ParseResult, ToolCallExtraction, ExternalParsers, extract_tool_names, opens_call, is_mimo_tool_template}`, `tools::coerce::{build_tool_call, coerce_param_value, tool_param_properties, is_container_type, matches_union_type}`, Task 6 `tools::spans::*`, Task 7 `tools::dialects::*`, Task 8 `tools::gemma4::{parse_gemma4_tool_call_fallback, remap_tool_call_names, parse_k2_tool_calls}`, Task 9 `stream_filter::{ToolCallStreamFilter, FilterOptions}` with `find_start_envelope`; `tests/common::tools::{Replay, calls_to_wire, profile, text_and_calls, tools_arg}`.
- Produces (`omlx_parse::tools::parse`):

```rust
pub fn parse_tool_calls(text: &str, tokenizer: Option<&TokenizerProfile>, tools: Option<&PyValue>,
    external: &dyn ExternalParsers, parse_errors: Option<&mut Vec<String>>) -> ParseResult;                       // line 2030
pub fn sanitize_tool_call_markup(text: &str, tokenizer: Option<&TokenizerProfile>, tools: Option<&PyValue>) -> String; // line 2355
pub fn parse_qwen_tool_calls(text: &str, tokenizer: Option<&TokenizerProfile>, tools: Option<&PyValue>, finish_reason: &str,
    external: &dyn ExternalParsers) -> (String, Option<Vec<ToolCall>>, Vec<String>);                              // line 2396
pub fn extract_tool_calls_with_thinking(thinking_content: &str, regular_content: &str, tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>, finish_reason: Option<&str>, external: &dyn ExternalParsers) -> ToolCallExtraction;  // line 2516
pub fn parse_tool_calls_with_thinking_fallback(thinking_content: &str, regular_content: &str, tokenizer: Option<&TokenizerProfile>,
    tools: Option<&PyValue>, external: &dyn ExternalParsers) -> ParseResult;                                      // line 2656
```

**Semantics:** port `omlx/api/tool_calling.py` lines 2030-2688 (`_parse_tool_calls_impl` becomes a private function).
- `tokenizer.tool_parser(text, tools)` is `external.native(text, tools)`; the parser's `__module__` is `tokenizer.tool_parser.module`. The goldens replay the recorded transcripts, so the order and the exact text of every native and K2 call must match Python's (the replay panics with "external call N text matches the transcript" otherwise).
- `leading_thinking_only(tokenizer)` reads only `think_start` and `name_or_path` (`extract_thinking(text, leading_only=True)` takes no tokenizer): implement `ThinkingTokenizer` for `TokenizerProfile` in `parse.rs` (`attr` answers those two fields, every other method returns `None`) and pass `tokenizer.map(|t| t as &dyn ThinkingTokenizer)`.
- The three places Python builds a `ToolCallStreamFilter` (line 2098 in `_parse_tool_calls_impl`, used only for `find_start_envelope`; line 2368 in `sanitize_tool_call_markup`, `consume_dsml_separator: false`; line 2575 in the DSML branch of `extract_tool_calls_with_thinking`) build `ToolCallStreamFilter::new(tokenizer, FilterOptions { tool_names: extract_tool_names(tools), .. }, Arc::new(NoExternalParsers))` with the flags Python passes. The filter needs an `Arc<dyn ExternalParsers + Send + Sync>` and these functions hold only `&dyn ExternalParsers`, so it cannot borrow theirs. The only filter path that calls an external parser is `finish()` with a pending `<ifm|tool_calls>` envelope (Python line 3823), which needs a K2 tokenizer feeding K2 markup through `sanitize_tool_call_markup`; no golden covers it (every `sanitize_tool_call_markup` and `extract_tool_calls_with_thinking` record has an empty `k2` transcript). There `NoExternalParsers` makes `parse_k2_tool_calls` return the raw text, where Python strips the envelope. Add this to the "Accepted divergences" list in `INVENTORY.md` (one line, naming `sanitize_tool_call_markup` with a K2 tokenizer) and do not change the Task 9 constructor.
- `parse_qwen_tool_calls` validates recovered calls with jsonschema (line 2486-2499): convert the schema and the decoded arguments to `serde_json::Value` (a `PyValue` with a non-finite float or a non-string key does not convert; treat that as a validation failure), build `jsonschema::validator_for(&schema)` (an error is Python's `SchemaError`) and require `is_valid(&instance)` (Python's `ValidationError`). Check the API with Context7 (`/stranger6667/jsonschema`) before writing it.
- `ToolCall.id` is not produced; `parse_errors` strings are copied verbatim from Python (`"malformed"`, ...).

- [ ] **Step 1: Write the failing tests.** Add `pub mod parse;` to `native/crates/omlx-parse/src/tools/mod.rs` after `pub mod gemma4;`. Create `native/crates/omlx-parse/tests/golden_parse.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
mod common;

use common::tools::{Replay, calls_to_wire, profile, text_and_calls, tools_arg};
use common::{arg, arg_str, check_records};
use omlx_parse::tools::parse::{
    extract_tool_calls_with_thinking, parse_qwen_tool_calls, parse_tool_calls,
    parse_tool_calls_with_thinking_fallback, sanitize_tool_call_markup,
};
use serde_json::{Value, json};

fn replay(rec: &Value) -> Replay {
    Replay::new(&rec["native"], &rec["k2"])
}

#[test]
fn parse_tool_calls_goldens() {
    check_records("tool_calls/parse_tool_calls.jsonl", 714, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        let result = parse_tool_calls(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref(),
            &replay(rec),
            None,
        );
        Ok(text_and_calls(&result))
    });
}

#[test]
fn parse_qwen_tool_calls_goldens() {
    check_records("tool_calls/parse_qwen_tool_calls.jsonl", 7, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        let (text, calls, errors) = parse_qwen_tool_calls(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref(),
            arg_str(rec, "finish_reason"),
            &replay(rec),
        );
        Ok(json!({"$tuple": [text, calls_to_wire(&calls), {"$tuple": errors}]}))
    });
}

#[test]
fn extract_tool_calls_with_thinking_goldens() {
    check_records(
        "tool_calls/extract_tool_calls_with_thinking.jsonl",
        43,
        |rec| {
            let tok = profile(arg(rec, "tokenizer"));
            let tools = tools_arg(rec);
            let out = extract_tool_calls_with_thinking(
                arg_str(rec, "thinking_content"),
                arg_str(rec, "regular_content"),
                tok.as_ref(),
                tools.as_ref(),
                arg(rec, "finish_reason").as_str(),
                &replay(rec),
            );
            Ok(json!({
                "cleaned_text": out.cleaned_text,
                "tool_calls": calls_to_wire(&out.tool_calls),
                "cleaned_thinking": out.cleaned_thinking,
                "tool_calls_from_thinking": out.tool_calls_from_thinking,
                "parse_errors": out.parse_errors,
            }))
        },
    );
}

#[test]
fn parse_tool_calls_with_thinking_fallback_goldens() {
    check_records(
        "tool_calls/parse_tool_calls_with_thinking_fallback.jsonl",
        6,
        |rec| {
            let tok = profile(arg(rec, "tokenizer"));
            let tools = tools_arg(rec);
            Ok(text_and_calls(&parse_tool_calls_with_thinking_fallback(
                arg_str(rec, "thinking_content"),
                arg_str(rec, "regular_content"),
                tok.as_ref(),
                tools.as_ref(),
                &replay(rec),
            )))
        },
    );
}

#[test]
fn sanitize_tool_call_markup_goldens() {
    check_records("tool_calls/sanitize_tool_call_markup.jsonl", 1, |rec| {
        let tok = profile(arg(rec, "tokenizer"));
        let tools = tools_arg(rec);
        Ok(json!(sanitize_tool_call_markup(
            arg_str(rec, "text"),
            tok.as_ref(),
            tools.as_ref()
        )))
    });
}
```

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse --test golden_parse`
Expected: compile error, `file not found for module parse`.

- [ ] **Step 2: Add the dependency.** In `native/crates/omlx-parse/Cargo.toml` add `jsonschema.workspace = true` between `indexmap.workspace = true` and `memchr.workspace = true`.

- [ ] **Step 3: Implement `native/crates/omlx-parse/src/tools/parse.rs`** to the interface and semantics above.

- [ ] **Step 4: Run the tests.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse`
Expected: every test binary passes: `golden_parse` 5, `golden_stream_filter` 5, `golden_gemma4` 3, `golden_dialects` 6, `golden_spans` 7, `golden_coerce` 5, `golden_thinking` 9, `py_expr` 4, `py_core` 9, `golden_wire` 1.

- [ ] **Step 5: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 6: Commit.**

```bash
git add native/crates/omlx-parse/Cargo.toml native/crates/omlx-parse/INVENTORY.md native/crates/omlx-parse/src/tools native/crates/omlx-parse/tests/golden_parse.rs
git commit -F - <<'MSG'
feat: port parse_tool_calls and the thinking-aware entry points

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
MSG
```

---

### Task 11: Exit check (E8)

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8, 9, 10

**Files:**
- Create: `.superpowers/sdd/protocol-units/exit-e8.md` (git-excluded workspace note; nothing in the repo changes, nothing is committed)

**Purpose:** run the exit criterion of `.superpowers/tracks.md`, Track D, on the merged branch: "E8 (every golden case equal with exact values; for the streaming units, at least 2,000 random chunkings per input corpus recorded from Python produce identical segment sequences in Rust)". This task writes no code. If a step fails, stop and report the failing command and its output; do not edit sources to make it pass.

**Amendment (after the review fixes):** the fix wave added reference cases and tests, so the counts below changed: the goldens hold 5,535 records, and the per-binary counts are `golden_dialects` 11, `golden_parse` 7, `golden_spans` 9, `py_core` 10, `py_expr` 5 (the others as listed).

- [ ] **Step 1: Confirm the goldens are unchanged and reproducible.** From the repo root, with the venv active:

Run: `git status --porcelain tests/conformance/goldens/unit native/crates/omlx-parse && wc -l tests/conformance/goldens/unit/*/*.jsonl | tail -1`
Expected: no `git status` lines, then `5509 total`.

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_tool_calls.py tests/conformance/test_extract_thinking.py tests/conformance/test_extract_stream_filter.py`
Expected: `5 passed` (about 45 s). This re-runs the three extractors into a temporary directory and compares byte for byte with the committed goldens, and checks that each streaming corpus holds at least 2,000 chunkings.

- [ ] **Step 2: Every golden case equal.**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-parse 2>&1 | grep -E '^(test result|     Running|error)'`
Expected: every `test result:` line reads `ok` with `0 failed`; the per-binary counts are `golden_coerce` 5, `golden_dialects` 6, `golden_gemma4` 3, `golden_parse` 5, `golden_spans` 7, `golden_stream_filter` 5, `golden_thinking` 9, `golden_wire` 1, `py_core` 9, `py_expr` 4 (plus the crate's unit and doc tests, if any, also `ok`).

- [ ] **Step 3: The chunking counts.** The two replay tests assert the exact number of chunkings they replayed, so Step 2 passing already proves them; confirm the numbers from the goldens:

Run: `wc -l tests/conformance/goldens/unit/stream_filter/chunkings.jsonl tests/conformance/goldens/unit/thinking/parser_chunkings.jsonl`
Expected: `2079` and `2016` lines, both at least 2,000.

- [ ] **Step 4: Lint.**

Run: `cd native && cargo fmt -p omlx-parse --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-parse --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

Run: `ruff check tests/conformance/extract/ tests/conformance/test_extract_*.py && ruff format --check tests/conformance/extract/ tests/conformance/test_extract_*.py`
Expected: `All checks passed!` and `6 files already formatted` (ignore the `pyproject.toml` deprecation warning). If sibling tracks have added files under `tests/conformance/extract/`, the formatted-file count is larger; what matters is no file listed as needing reformatting.

- [ ] **Step 5: Record the result.** Write `.superpowers/sdd/protocol-units/exit-e8.md` with the date, the HEAD commit (`git rev-parse HEAD`), and for each step the command and its pass/fail line. Do not `git add` it (`.superpowers/` is excluded). Report "E8 met" only if Steps 1 to 4 all passed.

