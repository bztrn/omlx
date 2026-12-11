# Contracts and EWP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Freeze the public HTTP contract (a committed OpenAPI snapshot and recorded HTTP goldens), define Engine Worker Protocol v1 (written spec plus JSON Schema), and build the tools that judge every later phase against them: the `omlx-ewp` crate (wire types, Unix-socket client with SSE parsing and drop-to-abort, server helpers, fake host), the `omlx-conform` binary (golden replayer with volatile-field masks and the semantic stream comparator, EWP conformance suite, `ewp-fake`), `omlx/worker/ewp_host.py` around the unchanged `EnginePool`, the golden recorder pytest plugin and the tiny model builder. Exit criteria E2 (library level) and E7 of the design spec.

**Architecture:** EWP v1 is HTTP/1.1 with JSON and SSE on a Unix socket under `/_engine/v1`; `docs/ewp/ewp-v1.md` is the normative text and `docs/ewp/ewp-v1.schema.json` defines every message, and the Rust wire types, the fake host, the Python host and the conformance suite are all checked against that schema. The golden recorder is a pytest plugin that patches Starlette's `_TestClientTransport.handle_request`: in record mode it writes every TestClient exchange of the chosen suites to JSONL; in replay mode it serves the test's own app with uvicorn on a Unix socket from a thread (so monkeypatches and mocks still apply, design R2) and sends each exchange through `omlx-conform replay`, which compares status, headers and bodies after masking declared volatile fields, and compares event streams by meaning (adjacent text deltas concatenated, structural events in order). `ewp_host.py` is an `APIRouter` factory over a pool getter; here it is tested on a FastAPI app served by uvicorn on a Unix socket, once with a stub pool and once with the real `EnginePool` on the tiny random llama model (design R3, R10); mounting it in worker mode is track F.

**Tech Stack:** Rust 1.97 (edition 2024, rust-version 1.90) with tokio 1.54, hyper 1.13 and hyper-util 0.1 (HTTP/1.1 client over `tokio::net::UnixStream`), axum 0.8 (servers), serde/serde_json 1.0 (preserve_order), jsonschema 0.65, regex 1.13, clap 4.6, anyhow, thiserror 2, base64 0.23, tempfile 3.27; Python 3.12.3 reference env with FastAPI, Starlette `TestClient` (on `httpx2`), uvicorn (h11), pydantic 2, pytest 9.1.1, `mlx[cpu]==0.32.5`, mlx-lm 0.32.3.dev8, tokenizers.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (sections 8 B2 and B4, 10, 10.1 rulings R2, R3, R8, R10, 11; exit criteria E2 and E7). Track definition: `.superpowers/tracks.md`, "Track B: contracts and EWP".

## Global Constraints

Repository and machine rules (from `.superpowers/tracks.md`), binding on every task:

- Machine: Linux x86_64, 4 cores. Rust 1.97, edition 2024; the workspace declares `rust-version = "1.90"`. No Apple Silicon, no Metal.
- Python reference env: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12.3). `omlx` is not installed in it: run Python from the worktree root so `import omlx` resolves to the worktree. `pytest.ini` puts `.`, `apps/omlx-web` and `apps/omlx-cuda-helper` on `sys.path`.
- Pytest: from the worktree root, `python -m pytest -p no:cacheprovider -n 0 <files>`.
- Cargo: from `<worktree>/native`, always with `CARGO_BUILD_JOBS=2` (other agents build at the same time). Commands below are written as `cd native && CARGO_BUILD_JOBS=2 cargo ...`; run them from the worktree root.
- Python lint: `ruff format` and `ruff check` (installed in the reference env; line length 88 from `pyproject.toml`) must be clean on every Python file this plan creates or changes.
- huggingface.co is blocked; never download a model or tokenizer. The tiny model is built locally (Task 6). Do not probe other hosts. Use Context7 (through ToolSearch) before using a crate or package API that this plan does not already show; versions are pinned in `native/Cargo.toml`.
- Apache-2.0 SPDX header (`// SPDX-License-Identifier: Apache-2.0` or `# SPDX-License-Identifier: Apache-2.0`) on every new source file. JSON and Markdown files carry none.
- No TODO or FIXME, no commented-out code, no debug prints. Comments only for non-obvious invariants, one or two lines, ASCII punctuation. Doc comments only on public items.
- Tests assert exact observable values. No sleep-based waits where an event can be awaited. (The EWP suite polls `/memory` with a 10 s deadline because EWP has no event for "model idle"; the fake host sleeps 2 ms per token so a client can act while a generation runs. Both are deliberate.)
- Do not skip, loosen or delete existing Python tests. Do not reformat lines you did not change. No file outside the owned paths changes.
- No `OMLX_*` environment variable that switches behaviour.
- Port behaviour; write original code.
- `cargo fmt` clean and `cargo clippy --all-targets -- -D warnings` clean for `omlx-ewp` and `omlx-conform`. No `unwrap()` or `expect()` outside tests and `main`. No `unsafe`.
- New dependencies only from `[workspace.dependencies]`; nothing is added to the root manifest. Crate manifests change in exactly two places: `base64.workspace = true` (Task 4) and `axum.workspace = true` (Task 5) under `[dependencies]` of `omlx-conform`. `omlx-ewp/Cargo.toml` is already complete at the base commit.
- `native/Cargo.lock`: cargo rewrites it as the manifests of this track change (Tasks 4 and 5 add dependencies to `omlx-conform`). Never `git add native/Cargo.lock`; Task 10 reports its state.
- Commit trailer for every commit in this plan (the commit steps below already include it):

```
Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
```

Owned paths (touch nothing else; `.superpowers/` is git-excluded scratch for this track):

- `docs/ewp/**`
- `native/crates/omlx-ewp/**`, `native/crates/omlx-conform/**`
- `omlx/worker/ewp_host.py`
- `tests/conformance/recorder.py`, `tests/conformance/tiny_model.py`, `tests/conformance/goldens/http/**`
- `tests/test_ewp_host.py`, `tests/conformance/test_recorder.py`, `tests/conformance/test_tiny_model.py`
- Workspace for notes and the exit results: `.superpowers/sdd/contracts-ewp/`

Existing state at the base commit (`eb928ec`; the later commits on `claude/native-rewrite`, plans and track C, touch none of this track's paths): `native/crates/omlx-ewp` has `Cargo.toml` (deps bytes, futures-util, http, http-body, http-body-util, hyper, hyper-util, serde, serde_json, thiserror, tokio, tokio-util, tracing, axum; dev-deps tempfile, jsonschema) and a `src/lib.rs` holding only the SPDX line and the crate doc comment. `native/crates/omlx-conform` has `Cargo.toml` (deps omlx-ewp, anyhow, bytes, clap, futures-util, http, http-body-util, hyper, hyper-util, indexmap, jsonschema, regex, serde, serde_json, similar, thiserror, tokio, tokio-util; dev-dep tempfile), a `src/lib.rs` with the SPDX line and doc comment, and `src/main.rs` with `fn main() {}`. `omlx/worker/__init__.py` and `tests/conformance/__init__.py` exist; `docs/ewp/` and `tests/conformance/goldens/http/` do not.

Execution: one chain, `contracts`, Tasks 1 to 9 in order in one worktree; Task 10 is the `exit` chain and runs after all tracks are merged. Python tasks 7 to 9 run tests that call `native/target/debug/omlx-conform`, which Task 5 builds; each of those tasks builds it again first because a fresh worktree has no `target/`.

Decisions this plan fixes (from the spec and the earlier probes, R8):

- The OpenAPI snapshot is `tests/conformance/goldens/http/openapi.json`, written by `python -m tests.conformance.recorder` as `json.dumps(spec, indent=2, sort_keys=True, ensure_ascii=False) + "\n"` with `info.version` set to `"0"` (the package version changes on every release and is not part of the contract). It includes the web UI pages because the wheel ships `omlx_web`; the generator puts `apps/omlx-web` on `sys.path` itself. It has 142 paths.
- HTTP goldens are the raw recordings of the four R2 suites (`tests/integration/test_server_endpoints.py`, `tests/test_sse_keepalive.py`, `tests/test_api_auth.py`, `tests/test_server_queue_full_handler.py`): 261 exchanges, one JSONL file per test module. Volatile fields are declared in `tests/conformance/goldens/http/masks.json`, not scrubbed from the recordings. Replays of those suites report zero differences with no exclusions.
- EWP ids are chosen by the client; the Python host keeps its own engine request ids, so an id can be reused as soon as its stream ended.

## Review Focus

The five failure modes most likely to bite a user of these tools while slipping past the happy-path tests, each pinned by a test in the task that owns the code:

1. **A client that walks away from a generation.** Dropping a `GenerationStream` (or closing the HTTP connection) must free the engine: the Python host must release its pool lease and abort the engine stream even when the disconnect arrives before the first byte. Tests: `native/crates/omlx-ewp/tests/client.rs` `dropping_the_stream_closes_the_connection` (Task 2), `tests/fake.rs` `dropping_the_stream_aborts_the_generation` (Task 3), `tests/test_ewp_host.py` `test_dropped_connection_aborts_the_generation` and `test_disconnect_before_the_first_byte_frees_the_id` (Task 8).
2. **A host that dies mid-stream.** A stream that ends without its terminal event must surface as `EwpError::HostDied`, never as a clean end, and an event after the terminal one is a protocol error. Tests: `tests/client.rs` `a_stream_that_ends_without_terminal_event_is_a_dead_host`, `an_event_after_the_terminal_is_a_protocol_error` (Task 2); `omlx-conform/tests/ewp_suite.rs` `a_host_that_drops_the_terminal_event_fails` (Task 5).
3. **SSE framing split at arbitrary byte boundaries.** CRLF line ends, comments, multi-line data and a chunk boundary inside any byte must parse identically. Test: `tests/sse.rs` `every_split_point_yields_the_same_items` (Task 1).
4. **Streams that differ only in chunking.** The replayer must accept the same text split differently and must reject a one-character change, a changed finish reason or a missing event, naming the field. Tests: `omlx-conform/tests/compare.rs` `streams_compare_concatenated_text_not_chunking`, `structural_stream_events_must_match` (Task 4); `tests/conformance/test_recorder.py` `test_replay_reports_a_seeded_mutation` (Task 9).
5. **Duplicate and malformed generation requests.** A second generation with a live id must get 409 `duplicate_generation` (not a second stream), malformed JSON, a bad id or an empty message list must get 400 `invalid_request` before any stream starts. Tests: `tests/fake.rs` `refusals_before_the_stream_are_status_errors` (Task 3), `tests/test_ewp_host.py` `test_invalid_generation_requests`, `test_duplicate_id_is_refused_while_live` (Task 8), suite checks `invalid_request` and `duplicate_id` (Task 5).

## Task list

| # | Title | Chain | Purpose |
|---|---|---|---|
| 1 | EWP v1 spec, JSON Schema, wire types and SSE parser | contracts | The protocol in prose and schema; serde types that match it; an incremental SSE parser |
| 2 | EWP server helpers and Unix-socket client | contracts | Client with SSE decoding, terminal-event rules and drop-to-abort; helpers to write hosts with axum |
| 3 | Fake EWP host | contracts | A deterministic host without a model for tests and `omlx-conform ewp-fake` |
| 4 | Golden format, masks and the semantic comparator | contracts | The JSONL exchange format, volatile-field masks and the unary/stream comparator in `omlx-conform` |
| 5 | Replayer, EWP conformance suite and the `omlx-conform` CLI | contracts | `replay`, `ewp` and `ewp-fake` subcommands |
| 6 | Tiny model builder | contracts | Deterministic tiny random llama checkpoint with a synthetic tokenizer (R3) |
| 7 | Golden HTTP recorder, Unix-socket server and OpenAPI snapshot | contracts | Record and replay TestClient exchanges; serve an app on a socket; the committed snapshot (B2) |
| 8 | `ewp_host.py` around the unchanged `EnginePool` | contracts | The Python EWP host and its tests, including the suite and the text-equality check on the tiny model (E7) |
| 9 | Recorded HTTP goldens and the E2 replay | contracts | Commit the goldens of the four R2 suites; replay reports zero differences and catches a seeded mutation |
| 10 | Exit check (E2, E7) | exit | Run every exit criterion on the merged branch and record the results |

---
### Task 1: EWP v1 spec, JSON Schema, wire types and SSE parser

**Model:** sonnet
**Chain:** contracts
**Depends on:** none

**Files:**
- Create: `docs/ewp/ewp-v1.md`, `docs/ewp/ewp-v1.schema.json`
- Create: `native/crates/omlx-ewp/src/types.rs`, `native/crates/omlx-ewp/src/sse.rs`
- Modify: `native/crates/omlx-ewp/src/lib.rs` (replace the whole file)
- Test: `native/crates/omlx-ewp/tests/schema.rs`, `native/crates/omlx-ewp/tests/sse.rs`

**Interfaces:**
- Consumes: nothing.
- Produces (later tasks import these exact names):
  - `omlx_ewp::SCHEMA_JSON: &str` (the schema file, via `include_str!`).
  - `omlx_ewp::types`: `EWP_VERSION: u32 = 1`, `EWP_PREFIX: &str = "/_engine/v1"`; structs `Hello { ewp, host, pid, mlx, families, capabilities }`, `Input::{Chat { messages, tools, chat_template_kwargs }, Completion { prompt }}` (serde tag `type`), `Sampling` (all `Option`, `Default`), `GenerationRequest { id, model, input, sampling }`, `Queued { id, model }`, `Loading { model }`, `Out { new_text, finished, finish_reason, prompt_tokens, completion_tokens, cached_tokens, tool_calls, new_token_ids }`, `ErrorInfo { code, message }`, `ErrorBody { error }`, `PrepareRequest`, `PrepareResponse { prompt, prompt_tokens, token_ids }`, `ModelRow`, `Memory`, `EvictRequest { abort_active }` (`Default`), `EvictResponse { id, evicted }`, `EmbeddingsRequest`, `EmbeddingsResponse`, `RerankRequest`, `RerankResponse`; enum `Event::{Queued, Loading, Out, Error}` with `name(&self) -> &'static str`, `is_terminal(&self) -> bool`, `decode(name: &str, data: &str) -> Result<Option<Event>, serde_json::Error>` (`Ok(None)` for an unknown name) and `data(&self) -> Result<String, serde_json::Error>`.
  - `omlx_ewp::sse`: `SseParser::new()`, `push(&mut self, chunk: &[u8]) -> Vec<SseItem>`, `is_idle(&self) -> bool`; `SseItem::{Event { event: String, data: String }, Comment(String)}`.

The written spec is normative; the schema has 21 `$defs` and never forbids additional properties (fields are only added within a major version). `Out` must satisfy: `finished == true` implies a non-empty `finish_reason`, `finished == false` implies `finish_reason: null`.

- [ ] **Step 1: Write the protocol documents**

`docs/ewp/ewp-v1.md`:

````markdown
# Engine Worker Protocol v1

The Engine Worker Protocol (EWP) is how a front door or a conformance tool talks to an engine host. A host is
any process that owns models and runs them: the Python host (`omlx/worker/ewp_host.py` around the unchanged
`EnginePool`), the native engine, or the fake host in `omlx-ewp`. The protocol is language neutral so that a
third host can be added without changing its clients.

Every JSON message is defined in [`ewp-v1.schema.json`](ewp-v1.schema.json) (JSON Schema draft 2020-12). Validate
a message against the `$defs` entry named in this document. The Rust wire types are in
`native/crates/omlx-ewp/src/types.rs`; the conformance suite is `omlx-conform ewp`.

## Transport

- HTTP/1.1 on a Unix domain socket. The pyhost socket is `<base>/run/pyhost.sock` and the native engine socket is
  `<base>/run/engine.sock`; the directory has mode 0700, which is the only access control.
- Every route is under the prefix `/_engine/v1`. The public listener answers 404 for any path under `/_engine/`.
- Request and response bodies are JSON (`application/json`, UTF-8) except the generation stream.
- A client opens one connection per call. Closing the connection of a generation stream aborts the generation.

## Versioning

- `GET /hello` reports the major version in `ewp`. This document is major version 1.
- Within a major version, fields and SSE event names are only added. A receiver ignores members it does not
  know and skips events whose name it does not know. No schema entry forbids additional properties.
- Removing or renaming a field, changing its type or meaning, or adding a required request field is a new
  major version under a new prefix.

## Errors

Every non-2xx answer has the body `ErrorBody`: `{"error": {"code": "<code>", "message": "<text>"}}`. The code is
one of:

| Code | Status | Meaning |
|---|---|---|
| `invalid_request` | 400 | The body does not match its schema, or the model cannot serve the call |
| `prefill_memory_exceeded` | 400 | The prompt does not fit the prefill memory limit |
| `model_not_found` | 404 | The host has no model with this id |
| `duplicate_generation` | 409 | A generation with this id is still running |
| `model_unavailable` | 409 | The model is loading, unloading or busy and cannot take the call now |
| `aborted` | 409 | The call was aborted by the host |
| `unsupported` | 501 | The host does not implement this route |
| `queue_full` | 503 | The scheduler queue is full; retry later |
| `insufficient_memory` | 507 | The model does not fit in memory |
| `internal` | 500 | Anything else |

Inside a generation stream the same codes arrive as the data of an `error` event (`ErrorInfo`).

## Routes

### `GET /hello`

Answer `Hello`: `ewp` (always 1), `host` (`python`, `native` or `fake`), `pid` of the host process, `mlx` (the
MLX version the host runs on), `families` (model families the host can load; `*` means every family the host
knows), `capabilities` (the optional routes it implements, from `generations`, `prepare`, `memory`, `evict`,
`embeddings`, `rerank`). A host always implements `hello`, `generations` and `DELETE /generations/{id}`.

### `POST /generations`

Body `GenerationRequest`:

- `id`: chosen by the client, matching `^[A-Za-z0-9._:-]{1,128}$`. While a generation with this id runs, a second
  request with the same id is refused with 409 `duplicate_generation`. The id may be reused once its stream ended.
- `model`: the model id.
- `input`: `{"type": "chat", "messages": [...], "tools": [...], "chat_template_kwargs": {...}}` with at least one
  message, or `{"type": "completion", "prompt": "..."}`. Messages and tools use the OpenAI chat shapes.
- `sampling` (optional): `max_tokens` (at least 1), `temperature` (at least 0), `top_p`, `top_k`, `min_p`,
  `repetition_penalty`, `presence_penalty`, `frequency_penalty`, `stop`, `seed`. An absent field takes the
  host's default for the model.

A request whose body is malformed is refused before the stream starts with 400 `invalid_request`. Otherwise the
answer is `200` with `content-type: text/event-stream`. Each event is

```
event: <name>
data: <one line of JSON>

```

| Event | Data | When |
|---|---|---|
| `queued` | `Queued`: `id`, `model` | Always first, exactly once |
| `loading` | `Loading`: `model` | At most once, before the first `out`, when the model has to be loaded |
| `out` | `Out` | One output delta |
| `error` | `ErrorInfo` | The generation failed; terminal |

`Out` carries one delta of `RequestOutput` (`omlx/request.py`): `new_text` (the text added by this step),
`finished`, `finish_reason` (`null` until `finished`, then a non-empty string such as `stop`, `length` or
`abort`), the running totals `prompt_tokens`, `completion_tokens` and `cached_tokens`, `tool_calls` (parsed tool
calls when the host parses them, else `null`) and optionally `new_token_ids`. `completion_tokens` never
decreases. A native host emits one `out` per decode step.

Rules every host follows and every client checks:

1. Events are ordered as they happened. The first event is `queued`.
2. There is exactly one terminal event: an `out` with `finished: true`, or an `error`. The stream ends after it.
3. A stream that ends without a terminal event means the host died; the client reports it as such.
4. While no event is ready, the host sends the comment line `: ka` followed by a blank line at least every
   10 seconds. Clients ignore comments.
5. The text of a generation is the concatenation of the `new_text` of its `out` events.

### `DELETE /generations/{id}`

Answer `204` with no body, always, also for an id that never ran or already ended. When the generation is
running it ends with a terminal `out` whose `finish_reason` is `abort`, `new_text` is empty and the usage totals
are those reached so far. Closing the connection of the stream aborts the generation the same way; no terminal
event can be delivered then.

### `POST /prepare`

Body `PrepareRequest` (`model` and a chat `input`). Answer `PrepareResponse`: the rendered `prompt`, its
`token_ids` and `prompt_tokens` (the number of token ids, equal to the `prompt_tokens` a generation of the same
input reports). 404 `model_not_found` for an unknown model; 501 `unsupported` when the model cannot render
prompts.

### `GET /memory`

Answer `Memory`: `resident_bytes` (memory held by loaded models), `reserved_bytes` (memory reserved by loads in
progress) and one `ModelRow` per known model: `id`, `loaded`, `loading`, `pinned`, `estimated_bytes`,
`resident_bytes`, `leases` (calls that hold the model) and `active` (running generations). A front door reads
both hosts' reports to arbitrate memory between them.

### `POST /models/{id}/evict`

Body `EvictRequest` (optional; `abort_active` defaults to false). Answer `EvictResponse`: `id` and `evicted`
(false when the model was busy and `abort_active` was false). 404 `model_not_found` for an unknown model. After
an eviction the next generation on the model reports `loading` again.

### `POST /embeddings` and `POST /rerank`

`EmbeddingsRequest` (`model`, `input` strings) answers `EmbeddingsResponse` (`embeddings`, one vector per input,
`total_tokens`, `dimensions`). `RerankRequest` (`model`, `query`, `documents`, optional `top_n`) answers
`RerankResponse` (`scores` per document in input order, `indices` of the best `top_n` documents, `total_tokens`).
A model of another kind is refused with 400 `invalid_request`.

### `POST /config/apply`

Reserved for pushing runtime settings to a host. Version 1 hosts answer 501 `unsupported`.
````

`docs/ewp/ewp-v1.schema.json`:

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://omlx.ai/schemas/ewp-v1.schema.json",
  "title": "Engine Worker Protocol v1",
  "description": "Every JSON message of EWP v1. Validate a message against one entry of $defs. No entry forbids additional properties: fields are only added within a major version.",
  "$defs": {
    "Hello": {
      "type": "object",
      "required": ["ewp", "host", "pid", "mlx", "families", "capabilities"],
      "properties": {
        "ewp": {"const": 1},
        "host": {"type": "string", "minLength": 1},
        "pid": {"type": "integer", "minimum": 1},
        "mlx": {"type": "string"},
        "families": {"type": "array", "items": {"type": "string", "minLength": 1}},
        "capabilities": {"type": "array", "items": {"type": "string", "minLength": 1}}
      }
    },
    "ChatInput": {
      "type": "object",
      "required": ["type", "messages"],
      "properties": {
        "type": {"const": "chat"},
        "messages": {"type": "array", "minItems": 1, "items": {"type": "object"}},
        "tools": {"type": "array", "items": {"type": "object"}},
        "chat_template_kwargs": {"type": "object"}
      }
    },
    "CompletionInput": {
      "type": "object",
      "required": ["type", "prompt"],
      "properties": {
        "type": {"const": "completion"},
        "prompt": {"type": "string"}
      }
    },
    "Input": {
      "oneOf": [{"$ref": "#/$defs/ChatInput"}, {"$ref": "#/$defs/CompletionInput"}]
    },
    "Sampling": {
      "type": "object",
      "properties": {
        "max_tokens": {"type": "integer", "minimum": 1},
        "temperature": {"type": "number", "minimum": 0},
        "top_p": {"type": "number"},
        "top_k": {"type": "integer", "minimum": 0},
        "min_p": {"type": "number"},
        "repetition_penalty": {"type": "number"},
        "presence_penalty": {"type": "number"},
        "frequency_penalty": {"type": "number"},
        "stop": {"type": "array", "items": {"type": "string"}},
        "seed": {"type": "integer", "minimum": 0}
      }
    },
    "GenerationRequest": {
      "type": "object",
      "required": ["id", "model", "input"],
      "properties": {
        "id": {"type": "string", "pattern": "^[A-Za-z0-9._:-]{1,128}$"},
        "model": {"type": "string", "minLength": 1},
        "input": {"$ref": "#/$defs/Input"},
        "sampling": {"$ref": "#/$defs/Sampling"}
      }
    },
    "Queued": {
      "type": "object",
      "required": ["id", "model"],
      "properties": {
        "id": {"type": "string"},
        "model": {"type": "string"}
      }
    },
    "Loading": {
      "type": "object",
      "required": ["model"],
      "properties": {
        "model": {"type": "string"}
      }
    },
    "Out": {
      "type": "object",
      "required": ["new_text", "finished", "finish_reason", "prompt_tokens", "completion_tokens"],
      "properties": {
        "new_text": {"type": "string"},
        "finished": {"type": "boolean"},
        "finish_reason": {"type": ["string", "null"]},
        "prompt_tokens": {"type": "integer", "minimum": 0},
        "completion_tokens": {"type": "integer", "minimum": 0},
        "cached_tokens": {"type": "integer", "minimum": 0},
        "tool_calls": {"type": ["array", "null"], "items": {"type": "object"}},
        "new_token_ids": {"type": "array", "items": {"type": "integer", "minimum": 0}}
      },
      "if": {"properties": {"finished": {"const": true}}},
      "then": {"properties": {"finish_reason": {"type": "string", "minLength": 1}}},
      "else": {"properties": {"finish_reason": {"type": "null"}}}
    },
    "ErrorInfo": {
      "type": "object",
      "required": ["code", "message"],
      "properties": {
        "code": {"type": "string", "pattern": "^[a-z_]+$"},
        "message": {"type": "string"}
      }
    },
    "ErrorBody": {
      "type": "object",
      "required": ["error"],
      "properties": {
        "error": {"$ref": "#/$defs/ErrorInfo"}
      }
    },
    "PrepareRequest": {
      "type": "object",
      "required": ["model", "input"],
      "properties": {
        "model": {"type": "string", "minLength": 1},
        "input": {"$ref": "#/$defs/ChatInput"}
      }
    },
    "PrepareResponse": {
      "type": "object",
      "required": ["prompt", "prompt_tokens", "token_ids"],
      "properties": {
        "prompt": {"type": "string"},
        "prompt_tokens": {"type": "integer", "minimum": 0},
        "token_ids": {"type": "array", "items": {"type": "integer", "minimum": 0}}
      }
    },
    "ModelRow": {
      "type": "object",
      "required": ["id", "loaded", "loading", "pinned", "estimated_bytes", "resident_bytes", "leases", "active"],
      "properties": {
        "id": {"type": "string", "minLength": 1},
        "loaded": {"type": "boolean"},
        "loading": {"type": "boolean"},
        "pinned": {"type": "boolean"},
        "estimated_bytes": {"type": "integer", "minimum": 0},
        "resident_bytes": {"type": "integer", "minimum": 0},
        "leases": {"type": "integer", "minimum": 0},
        "active": {"type": "integer", "minimum": 0}
      }
    },
    "Memory": {
      "type": "object",
      "required": ["resident_bytes", "reserved_bytes", "models"],
      "properties": {
        "resident_bytes": {"type": "integer", "minimum": 0},
        "reserved_bytes": {"type": "integer", "minimum": 0},
        "models": {"type": "array", "items": {"$ref": "#/$defs/ModelRow"}}
      }
    },
    "EvictRequest": {
      "type": "object",
      "properties": {
        "abort_active": {"type": "boolean"}
      }
    },
    "EvictResponse": {
      "type": "object",
      "required": ["id", "evicted"],
      "properties": {
        "id": {"type": "string"},
        "evicted": {"type": "boolean"}
      }
    },
    "EmbeddingsRequest": {
      "type": "object",
      "required": ["model", "input"],
      "properties": {
        "model": {"type": "string", "minLength": 1},
        "input": {"type": "array", "minItems": 1, "items": {"type": "string"}}
      }
    },
    "EmbeddingsResponse": {
      "type": "object",
      "required": ["embeddings", "total_tokens", "dimensions"],
      "properties": {
        "embeddings": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}},
        "total_tokens": {"type": "integer", "minimum": 0},
        "dimensions": {"type": "integer", "minimum": 0}
      }
    },
    "RerankRequest": {
      "type": "object",
      "required": ["model", "query", "documents"],
      "properties": {
        "model": {"type": "string", "minLength": 1},
        "query": {"type": "string"},
        "documents": {"type": "array", "minItems": 1, "items": {"type": "string"}},
        "top_n": {"type": "integer", "minimum": 1}
      }
    },
    "RerankResponse": {
      "type": "object",
      "required": ["scores", "indices", "total_tokens"],
      "properties": {
        "scores": {"type": "array", "items": {"type": "number"}},
        "indices": {"type": "array", "items": {"type": "integer", "minimum": 0}},
        "total_tokens": {"type": "integer", "minimum": 0}
      }
    }
  }
}
```

- [ ] **Step 2: Write the failing tests**

`native/crates/omlx-ewp/tests/schema.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The wire types serialize to messages the committed JSON Schema accepts.

use omlx_ewp::SCHEMA_JSON;
use omlx_ewp::types::{
    EmbeddingsRequest, EmbeddingsResponse, ErrorBody, ErrorInfo, EvictRequest, EvictResponse,
    GenerationRequest, Hello, Input, Loading, Memory, ModelRow, Out, PrepareRequest,
    PrepareResponse, Queued, RerankRequest, RerankResponse, Sampling,
};
use serde::Serialize;
use serde_json::{Value, json};

fn errors(definition: &str, instance: &Value) -> Vec<String> {
    let mut schema: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
    assert!(
        schema["$defs"].get(definition).is_some(),
        "no $defs/{definition}"
    );
    schema["$ref"] = json!(format!("#/$defs/{definition}"));
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator
        .iter_errors(instance)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect()
}

fn assert_valid<T: Serialize>(definition: &str, value: &T) {
    let instance = serde_json::to_value(value).unwrap();
    assert_eq!(errors(definition, &instance), Vec::<String>::new());
}

fn chat() -> Input {
    Input::Chat {
        messages: vec![json!({"role": "user", "content": "hello world"})],
        tools: None,
        chat_template_kwargs: None,
    }
}

fn out(finished: bool, finish_reason: Option<&str>) -> Out {
    Out {
        new_text: "t0".to_owned(),
        finished,
        finish_reason: finish_reason.map(str::to_owned),
        prompt_tokens: 2,
        completion_tokens: 1,
        cached_tokens: 0,
        tool_calls: None,
        new_token_ids: Some(vec![0]),
    }
}

#[test]
fn schema_is_a_valid_draft_2020_12_document() {
    let schema: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert!(jsonschema::meta::is_valid(&schema));
    assert_eq!(schema["$defs"].as_object().unwrap().len(), 21);
}

#[test]
fn every_wire_type_matches_its_definition() {
    assert_valid(
        "Hello",
        &Hello {
            ewp: 1,
            host: "fake".to_owned(),
            pid: 7,
            mlx: "0.0.0".to_owned(),
            families: vec!["fake".to_owned()],
            capabilities: vec!["generations".to_owned()],
        },
    );
    assert_valid(
        "GenerationRequest",
        &GenerationRequest {
            id: "g-1".to_owned(),
            model: "m".to_owned(),
            input: chat(),
            sampling: Sampling {
                max_tokens: Some(4),
                temperature: Some(0.0),
                stop: Some(vec!["x".to_owned()]),
                ..Sampling::default()
            },
        },
    );
    assert_valid(
        "GenerationRequest",
        &GenerationRequest {
            id: "g-2".to_owned(),
            model: "m".to_owned(),
            input: Input::Completion {
                prompt: "hello".to_owned(),
            },
            sampling: Sampling::default(),
        },
    );
    assert_valid(
        "Queued",
        &Queued {
            id: "g-1".to_owned(),
            model: "m".to_owned(),
        },
    );
    assert_valid(
        "Loading",
        &Loading {
            model: "m".to_owned(),
        },
    );
    assert_valid("Out", &out(false, None));
    assert_valid("Out", &out(true, Some("length")));
    let error = ErrorInfo {
        code: "model_not_found".to_owned(),
        message: "Model 'x' not found".to_owned(),
    };
    assert_valid("ErrorInfo", &error);
    assert_valid("ErrorBody", &ErrorBody { error });
    assert_valid(
        "PrepareRequest",
        &PrepareRequest {
            model: "m".to_owned(),
            input: chat(),
        },
    );
    assert_valid(
        "PrepareResponse",
        &PrepareResponse {
            prompt: "hello world".to_owned(),
            prompt_tokens: 2,
            token_ids: vec![0, 1],
        },
    );
    let row = ModelRow {
        id: "m".to_owned(),
        loaded: true,
        loading: false,
        pinned: false,
        estimated_bytes: 1000,
        resident_bytes: 1000,
        leases: 0,
        active: 0,
    };
    assert_valid("ModelRow", &row);
    assert_valid(
        "Memory",
        &Memory {
            resident_bytes: 1000,
            reserved_bytes: 0,
            models: vec![row],
        },
    );
    assert_valid("EvictRequest", &EvictRequest { abort_active: true });
    assert_valid(
        "EvictResponse",
        &EvictResponse {
            id: "m".to_owned(),
            evicted: true,
        },
    );
    assert_valid(
        "EmbeddingsRequest",
        &EmbeddingsRequest {
            model: "e".to_owned(),
            input: vec!["a b".to_owned()],
        },
    );
    assert_valid(
        "EmbeddingsResponse",
        &EmbeddingsResponse {
            embeddings: vec![vec![3.0, 1.0]],
            total_tokens: 2,
            dimensions: 2,
        },
    );
    assert_valid(
        "RerankRequest",
        &RerankRequest {
            model: "r".to_owned(),
            query: "q".to_owned(),
            documents: vec!["a".to_owned()],
            top_n: Some(1),
        },
    );
    assert_valid(
        "RerankResponse",
        &RerankResponse {
            scores: vec![1.0],
            indices: vec![0],
            total_tokens: 1,
        },
    );
}

#[test]
fn schema_rejects_messages_that_break_the_protocol() {
    let unfinished_with_reason = json!({
        "new_text": "", "finished": false, "finish_reason": "stop",
        "prompt_tokens": 0, "completion_tokens": 0
    });
    assert_eq!(errors("Out", &unfinished_with_reason).len(), 1);
    let finished_without_reason = json!({
        "new_text": "", "finished": true, "finish_reason": null,
        "prompt_tokens": 0, "completion_tokens": 0
    });
    assert_eq!(errors("Out", &finished_without_reason).len(), 1);
    let bad_id = json!({
        "id": "has space", "model": "m",
        "input": {"type": "completion", "prompt": "x"}
    });
    assert_eq!(errors("GenerationRequest", &bad_id).len(), 1);
    let empty_chat = json!({
        "id": "g", "model": "m", "input": {"type": "chat", "messages": []}
    });
    assert!(!errors("GenerationRequest", &empty_chat).is_empty());
    let wrong_version = json!({
        "ewp": 2, "host": "x", "pid": 1, "mlx": "", "families": [], "capabilities": []
    });
    assert_eq!(errors("Hello", &wrong_version).len(), 1);
}

#[test]
fn schema_accepts_fields_added_later() {
    let future = json!({
        "id": "g", "model": "m", "input": {"type": "completion", "prompt": "x"},
        "priority": 3
    });
    assert_eq!(errors("GenerationRequest", &future), Vec::<String>::new());
    let parsed: GenerationRequest = serde_json::from_value(future).unwrap();
    assert_eq!(parsed.id, "g");
}
```

`native/crates/omlx-ewp/tests/sse.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The SSE parser over arbitrary chunkings, and the event codec of the wire types.

use omlx_ewp::sse::{SseItem, SseParser};
use omlx_ewp::types::{ErrorInfo, Event, Queued};

const STREAM: &[u8] =
    b": ka\r\n\r\nevent: queued\r\ndata: {\"id\":\"g\",\"model\":\"m\"}\r\n\r\ndata: a\ndata:b\nid: 7\n\n";

fn expected() -> Vec<SseItem> {
    vec![
        SseItem::Comment("ka".to_owned()),
        SseItem::Event {
            event: "queued".to_owned(),
            data: r#"{"id":"g","model":"m"}"#.to_owned(),
        },
        SseItem::Event {
            event: "message".to_owned(),
            data: "a\nb".to_owned(),
        },
    ]
}

#[test]
fn every_split_point_yields_the_same_items() {
    for split in 0..=STREAM.len() {
        let mut parser = SseParser::new();
        let mut items = parser.push(&STREAM[..split]);
        items.extend(parser.push(&STREAM[split..]));
        assert_eq!(items, expected(), "split at {split}");
        assert!(parser.is_idle());
    }
    let mut parser = SseParser::new();
    let items: Vec<SseItem> = STREAM
        .iter()
        .flat_map(|byte| parser.push(&[*byte]))
        .collect();
    assert_eq!(items, expected());
}

#[test]
fn an_unterminated_event_stays_buffered() {
    let mut parser = SseParser::new();
    assert_eq!(
        parser.push(b"event: out\ndata: {}\n"),
        Vec::<SseItem>::new()
    );
    assert!(!parser.is_idle());
    assert_eq!(
        parser.push(b"\n"),
        [SseItem::Event {
            event: "out".to_owned(),
            data: "{}".to_owned()
        }]
    );
    assert_eq!(parser.push(b"event: lone\n\n"), Vec::<SseItem>::new());
    assert!(parser.is_idle());
}

#[test]
fn events_encode_and_decode_by_name() {
    let queued = Event::Queued(Queued {
        id: "g".to_owned(),
        model: "m".to_owned(),
    });
    assert_eq!(queued.name(), "queued");
    assert_eq!(queued.data().unwrap(), r#"{"id":"g","model":"m"}"#);
    assert!(!queued.is_terminal());
    assert_eq!(
        Event::decode("queued", r#"{"id":"g","model":"m","later":true}"#).unwrap(),
        Some(queued)
    );
    let error = Event::decode("error", r#"{"code":"internal","message":"x"}"#)
        .unwrap()
        .unwrap();
    assert_eq!(
        error,
        Event::Error(ErrorInfo {
            code: "internal".to_owned(),
            message: "x".to_owned()
        })
    );
    assert!(error.is_terminal());
    assert_eq!(Event::decode("progress", "{}").unwrap(), None);
    assert!(Event::decode("out", r#"{"new_text":"x"}"#).is_err());
    let out = Event::decode(
        "out",
        r#"{"new_text":"x","finished":true,"finish_reason":"stop","prompt_tokens":1,"completion_tokens":2}"#,
    )
    .unwrap()
    .unwrap();
    assert!(out.is_terminal());
}
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp --test schema --test sse`
Expected: FAIL to compile with `error[E0432]: unresolved import` for `omlx_ewp::SCHEMA_JSON`, `omlx_ewp::types` and `omlx_ewp::sse`.

- [ ] **Step 4: Implement the wire types, the SSE parser and the crate root**

`native/crates/omlx-ewp/src/types.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Wire types of the Engine Worker Protocol v1.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Protocol major version carried in `hello.ewp`.
pub const EWP_VERSION: u32 = 1;
/// Path prefix of every EWP v1 route.
pub const EWP_PREFIX: &str = "/_engine/v1";

/// Answer of `GET /hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub ewp: u32,
    pub host: String,
    pub pid: u32,
    pub mlx: String,
    pub families: Vec<String>,
    pub capabilities: Vec<String>,
}

/// What a generation or a prepare call runs on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    Chat {
        messages: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tools: Option<Vec<Value>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat_template_kwargs: Option<Map<String, Value>>,
    },
    Completion {
        prompt: String,
    },
}

/// Sampling options; an absent field takes the host default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sampling {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Body of `POST /generations`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerationRequest {
    pub id: String,
    pub model: String,
    pub input: Input,
    #[serde(default)]
    pub sampling: Sampling,
}

/// Data of the `queued` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub id: String,
    pub model: String,
}

/// Data of the `loading` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loading {
    pub model: String,
}

/// Data of the `out` event: one output delta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Out {
    pub new_text: String,
    pub finished: bool,
    pub finish_reason: Option<String>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub tool_calls: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_token_ids: Option<Vec<u32>>,
}

/// Data of the `error` event and the `error` member of an error body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
}

/// Body of every non-2xx answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorInfo,
}

/// One event of a generation stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Queued(Queued),
    Loading(Loading),
    Out(Out),
    Error(ErrorInfo),
}

impl Event {
    /// The SSE event name.
    pub fn name(&self) -> &'static str {
        match self {
            Event::Queued(_) => "queued",
            Event::Loading(_) => "loading",
            Event::Out(_) => "out",
            Event::Error(_) => "error",
        }
    }

    /// True for the one event that ends a stream.
    pub fn is_terminal(&self) -> bool {
        match self {
            Event::Out(out) => out.finished,
            Event::Error(_) => true,
            Event::Queued(_) | Event::Loading(_) => false,
        }
    }

    /// Decode an SSE event; `Ok(None)` for an event name this version does not know.
    pub fn decode(name: &str, data: &str) -> Result<Option<Event>, serde_json::Error> {
        Ok(Some(match name {
            "queued" => Event::Queued(serde_json::from_str(data)?),
            "loading" => Event::Loading(serde_json::from_str(data)?),
            "out" => Event::Out(serde_json::from_str(data)?),
            "error" => Event::Error(serde_json::from_str(data)?),
            _ => return Ok(None),
        }))
    }

    /// The JSON text of the event data.
    pub fn data(&self) -> Result<String, serde_json::Error> {
        match self {
            Event::Queued(data) => serde_json::to_string(data),
            Event::Loading(data) => serde_json::to_string(data),
            Event::Out(data) => serde_json::to_string(data),
            Event::Error(data) => serde_json::to_string(data),
        }
    }
}

/// Body of `POST /prepare`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareRequest {
    pub model: String,
    pub input: Input,
}

/// Answer of `POST /prepare`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareResponse {
    pub prompt: String,
    pub prompt_tokens: u64,
    pub token_ids: Vec<u32>,
}

/// One model row of `GET /memory`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub loaded: bool,
    pub loading: bool,
    pub pinned: bool,
    pub estimated_bytes: u64,
    pub resident_bytes: u64,
    pub leases: u32,
    pub active: u32,
}

/// Answer of `GET /memory`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub resident_bytes: u64,
    pub reserved_bytes: u64,
    pub models: Vec<ModelRow>,
}

/// Body of `POST /models/{id}/evict`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EvictRequest {
    #[serde(default)]
    pub abort_active: bool,
}

/// Answer of `POST /models/{id}/evict`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvictResponse {
    pub id: String,
    pub evicted: bool,
}

/// Body of `POST /embeddings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingsRequest {
    pub model: String,
    pub input: Vec<String>,
}

/// Answer of `POST /embeddings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingsResponse {
    pub embeddings: Vec<Vec<f64>>,
    pub total_tokens: u64,
    pub dimensions: u32,
}

/// Body of `POST /rerank`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RerankRequest {
    pub model: String,
    pub query: String,
    pub documents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_n: Option<u32>,
}

/// Answer of `POST /rerank`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RerankResponse {
    pub scores: Vec<f64>,
    pub indices: Vec<u32>,
    pub total_tokens: u64,
}
```

`native/crates/omlx-ewp/src/sse.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Incremental parser for `text/event-stream` bodies.

/// One parsed item of an event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    /// An event with its name (`message` when the stream gave none) and data.
    Event { event: String, data: String },
    /// A comment line, without the leading colon and one optional space.
    Comment(String),
}

/// Parser that accepts a body in arbitrary chunks. Lines end in LF or CRLF.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
}

impl SseParser {
    /// A parser at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the next chunk and return the items it completes.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseItem> {
        let mut items = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            let line = String::from_utf8_lossy(&self.line).into_owned();
            self.line.clear();
            self.take_line(&line, &mut items);
        }
        items
    }

    /// True when no partial line and no undispatched event is buffered.
    pub fn is_idle(&self) -> bool {
        self.line.is_empty() && self.event.is_none() && self.data.is_empty()
    }

    fn take_line(&mut self, line: &str, items: &mut Vec<SseItem>) {
        if line.is_empty() {
            let event = self.event.take();
            if !self.data.is_empty() {
                items.push(SseItem::Event {
                    event: event.unwrap_or_else(|| "message".to_owned()),
                    data: self.data.join("\n"),
                });
                self.data.clear();
            }
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "" => items.push(SseItem::Comment(value.to_owned())),
            "event" => self.event = Some(value.to_owned()),
            "data" => self.data.push(value.to_owned()),
            _ => {}
        }
    }
}
```

`native/crates/omlx-ewp/src/lib.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Engine Worker Protocol v1: wire types, client, server helpers and a fake host.

pub mod sse;
pub mod types;

/// The JSON Schema of every EWP v1 message, as committed under `docs/ewp`.
pub const SCHEMA_JSON: &str = include_str!("../../../../docs/ewp/ewp-v1.schema.json");
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp --test schema --test sse`
Expected: `test result: ok. 4 passed` (schema) and `test result: ok. 3 passed` (sse).

- [ ] **Step 6: Lint**

Run: `cd native && cargo fmt -p omlx-ewp --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-ewp --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warning.

- [ ] **Step 7: Commit**

```bash
git add docs/ewp/ewp-v1.md \
  docs/ewp/ewp-v1.schema.json \
  native/crates/omlx-ewp/src/lib.rs \
  native/crates/omlx-ewp/src/types.rs \
  native/crates/omlx-ewp/src/sse.rs \
  native/crates/omlx-ewp/tests/schema.rs \
  native/crates/omlx-ewp/tests/sse.rs
git commit -F - <<'EOF'
feat: define engine worker protocol v1 and its wire types

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 2: EWP server helpers and Unix-socket client

**Model:** sonnet
**Chain:** contracts
**Depends on:** 1

**Files:**
- Create: `native/crates/omlx-ewp/src/server.rs`, `native/crates/omlx-ewp/src/client.rs`
- Modify: `native/crates/omlx-ewp/src/lib.rs` (replace the whole file: adds `pub mod client;` and `pub mod server;`)
- Test: `native/crates/omlx-ewp/tests/client.rs`

**Interfaces:**
- Consumes (Task 1): `omlx_ewp::types::{EWP_PREFIX, Event, ErrorBody, ErrorInfo, GenerationRequest, Hello, Memory, PrepareRequest, PrepareResponse, EvictRequest, EvictResponse, EmbeddingsRequest, EmbeddingsResponse, RerankRequest, RerankResponse}`, `Event::{name, is_terminal, decode, data}`; `omlx_ewp::sse::{SseParser, SseItem}`.
- Produces:
  - `omlx_ewp::server`: `KEEPALIVE_FRAME: &[u8] = b": ka\n\n"`, `event_frame(event: &Event) -> Result<Bytes, serde_json::Error>` (`event: <name>\ndata: <json>\n\n`), `error_response(status: StatusCode, code: &str, message: &str) -> axum::response::Response`, `event_stream_response<S: Stream<Item = Bytes> + Send + 'static>(frames: S) -> Response` (headers `content-type: text/event-stream`, `cache-control: no-cache`), `bind(path: &Path) -> std::io::Result<tokio::net::UnixListener>` (removes a stale socket file first).
  - `omlx_ewp::client`: `EwpError::{Connect { path, source }, Transport(hyper::Error), Status { status: u16, code: String, message: String }, Decode(String), HostDied}` (Display: `connect <path>: <io error>`, `transport: ..`, `http <status>: <code>: <message>`, `decode: ..`, `the stream ended without a terminal event`); `exchange<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(io: S, request: Request<Full<Bytes>>) -> Result<(Response<Incoming>, Connection), hyper::Error>` (one HTTP/1.1 exchange; dropping the returned `Connection` closes the socket); `EwpClient::new(socket: impl Into<PathBuf>)`, `socket(&self) -> &Path`, `raw(&self, Method, route: &str, body: Option<Vec<u8>>) -> Result<(StatusCode, Bytes), EwpError>` (route is relative to `/_engine/v1`), `hello`, `memory`, `prepare(&PrepareRequest)`, `evict(model: &str, &EvictRequest)`, `embeddings(&EmbeddingsRequest)`, `rerank(&RerankRequest)`, `delete_generation(id: &str) -> Result<(), EwpError>` (expects 204), `generate(&GenerationRequest) -> Result<GenerationStream, EwpError>`; `GenerationStream::next(&mut self) -> Result<Option<Event>, EwpError>` (`Ok(None)` only after the terminal event and the end of the body; `HostDied` when the body ends first; `Decode("event '<name>' after the terminal event")` for anything after it; comments and unknown event names are skipped) and `keepalives(&self) -> u64`. Dropping a `GenerationStream` closes its connection, which is how a client aborts a generation.
  - A non-2xx answer becomes `EwpError::Status`; when the body is not an `ErrorBody` the code is `unknown` and the message is the body text.

The client opens one Unix-socket connection per call (`Host: ewp`, `content-type: application/json` when there is a body) and never pools connections: a dropped stream must close its own socket so the host sees the disconnect.

- [ ] **Step 1: Write the failing tests**

These tests run the client against hand-written axum routes served by `bind`; the fake host comes in Task 3.

`native/crates/omlx-ewp/tests/client.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The client against hand-written hosts over a Unix socket.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::routing::{get, post};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{Method, StatusCode};
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::server::{KEEPALIVE_FRAME, bind, error_response, event_frame, event_stream_response};
use omlx_ewp::types::{Event, GenerationRequest, Input, Out, Sampling};
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::oneshot;

struct Served {
    client: EwpClient,
    _dir: TempDir,
}

fn serve(router: Router) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("ewp.sock");
    let listener = bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    Served {
        client: EwpClient::new(path),
        _dir: dir,
    }
}

fn request(id: &str, model: &str, max_tokens: u32) -> GenerationRequest {
    GenerationRequest {
        id: id.to_owned(),
        model: model.to_owned(),
        input: Input::Chat {
            messages: vec![json!({"role": "user", "content": "hello big world"})],
            tools: None,
            chat_template_kwargs: None,
        },
        sampling: Sampling {
            max_tokens: Some(max_tokens),
            ..Sampling::default()
        },
    }
}

fn out(event: &Event) -> &Out {
    match event {
        Event::Out(out) => out,
        other => panic!("expected out, got {other:?}"),
    }
}

#[tokio::test]
async fn keepalives_and_unknown_events_are_skipped() {
    let frames = vec![
        Bytes::from_static(KEEPALIVE_FRAME),
        Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\",\"later\":1}\n\n"),
        Bytes::from_static(b"event: progress\ndata: {\"percent\":50}\n\n"),
        Bytes::from_static(KEEPALIVE_FRAME),
        event_frame(&Event::Out(Out {
            new_text: "hi".to_owned(),
            finished: true,
            finish_reason: Some("stop".to_owned()),
            prompt_tokens: 1,
            completion_tokens: 1,
            cached_tokens: 0,
            tool_calls: None,
            new_token_ids: None,
        }))
        .unwrap(),
    ];
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let frames = frames.clone();
            async move { event_stream_response(stream::iter(frames)) }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    let last = stream.next().await.unwrap().unwrap();
    assert_eq!(out(&last).new_text, "hi");
    assert_eq!(stream.next().await.unwrap(), None);
    assert_eq!(stream.keepalives(), 2);
}

#[tokio::test]
async fn an_event_after_the_terminal_is_a_protocol_error() {
    let frames = vec![
        Bytes::from_static(b"event: error\ndata: {\"code\":\"internal\",\"message\":\"x\"}\n\n"),
        Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\"}\n\n"),
    ];
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let frames = frames.clone();
            async move { event_stream_response(stream::iter(frames)) }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "error");
    match stream.next().await {
        Err(EwpError::Decode(message)) => {
            assert_eq!(message, "event 'queued' after the terminal event");
        }
        other => panic!("expected decode error, got {other:?}"),
    }
}

#[tokio::test]
async fn connect_failure_names_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let client = EwpClient::new(dir.path().join("absent.sock"));
    let error = client.hello().await.unwrap_err();
    assert!(matches!(error, EwpError::Connect { .. }), "{error:?}");
    assert!(error.to_string().contains("absent.sock"));
}

fn queued_frame() -> Bytes {
    Bytes::from_static(b"event: queued\ndata: {\"id\":\"g1\",\"model\":\"m\"}\n\n")
}

#[tokio::test]
async fn a_stream_that_ends_without_terminal_event_is_a_dead_host() {
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(|| async { event_stream_response(stream::iter(vec![queued_frame()])) }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    assert!(matches!(stream.next().await, Err(EwpError::HostDied)));
}

#[tokio::test]
async fn dropping_the_stream_closes_the_connection() {
    let (closed_tx, closed_rx) = oneshot::channel::<()>();
    let guard = Arc::new(Mutex::new(Some(closed_tx)));
    let router = Router::new().route(
        "/_engine/v1/generations",
        post(move || {
            let sender = guard.lock().unwrap().take();
            async move {
                let frames = stream::iter(vec![queued_frame()])
                    .chain(stream::pending())
                    .map(move |frame| {
                        let _held_until_the_body_is_dropped = &sender;
                        frame
                    });
                event_stream_response(frames)
            }
        }),
    );
    let served = serve(router);
    let mut stream = served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    drop(stream);
    assert!(closed_rx.await.is_err());
}

#[tokio::test]
async fn error_bodies_become_status_errors() {
    let router = Router::new()
        .route(
            "/_engine/v1/generations",
            post(|| async { error_response(StatusCode::CONFLICT, "duplicate_generation", "busy") }),
        )
        .route(
            "/_engine/v1/hello",
            get(|| async { (StatusCode::BAD_GATEWAY, "upstream down") }),
        );
    let served = serve(router);
    match served
        .client
        .generate(&request("g1", "m", 1))
        .await
        .unwrap_err()
    {
        EwpError::Status {
            status,
            code,
            message,
        } => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (409, "duplicate_generation", "busy")
        ),
        other => panic!("expected status error, got {other:?}"),
    }
    let error = served.client.hello().await.unwrap_err();
    assert_eq!(error.to_string(), "http 502: unknown: upstream down");
    let (status, body) = served
        .client
        .raw(Method::GET, "/missing", None)
        .await
        .unwrap();
    assert_eq!((status, body.len()), (StatusCode::NOT_FOUND, 0));
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp --test client`
Expected: FAIL to compile with `error[E0432]: unresolved import` for `omlx_ewp::client` and `omlx_ewp::server`.

- [ ] **Step 3: Implement the server helpers, the client and the crate root**

`native/crates/omlx-ewp/src/server.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Helpers for writing an EWP host with axum.

use std::convert::Infallible;
use std::path::Path;

use axum::Json;
use axum::body::Body;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use http::{StatusCode, header};
use tokio::net::UnixListener;

use crate::types::{ErrorBody, ErrorInfo, Event};

/// The comment a host sends when a generation stream has been silent.
pub const KEEPALIVE_FRAME: &[u8] = b": ka\n\n";

/// Encode one event as an SSE frame.
pub fn event_frame(event: &Event) -> Result<Bytes, serde_json::Error> {
    let data = event.data()?;
    Ok(Bytes::from(format!(
        "event: {}\ndata: {data}\n\n",
        event.name()
    )))
}

/// A JSON error answer with the EWP error body.
pub fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    let body = ErrorBody {
        error: ErrorInfo {
            code: code.to_owned(),
            message: message.to_owned(),
        },
    };
    (status, Json(body)).into_response()
}

/// A `text/event-stream` answer made of already encoded frames.
pub fn event_stream_response<S>(frames: S) -> Response
where
    S: Stream<Item = Bytes> + Send + 'static,
{
    let body = Body::from_stream(frames.map(Ok::<Bytes, Infallible>));
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// Bind a Unix socket at `path`, replacing a socket file left by an earlier run.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    UnixListener::bind(path)
}
```

`native/crates/omlx-ewp/src/client.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! EWP client over a Unix socket: one connection per call, drop to abort.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;

use crate::sse::{SseItem, SseParser};
use crate::types::{
    EWP_PREFIX, EmbeddingsRequest, EmbeddingsResponse, ErrorBody, Event, EvictRequest,
    EvictResponse, GenerationRequest, Hello, Memory, PrepareRequest, PrepareResponse,
    RerankRequest, RerankResponse,
};

/// Failure of an EWP call.
#[derive(Debug, thiserror::Error)]
pub enum EwpError {
    #[error("connect {path}: {source}")]
    Connect {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("transport: {0}")]
    Transport(#[from] hyper::Error),
    #[error("http {status}: {code}: {message}")]
    Status {
        status: u16,
        code: String,
        message: String,
    },
    #[error("decode: {0}")]
    Decode(String),
    #[error("the stream ended without a terminal event")]
    HostDied,
}

/// The connection task of one exchange; dropping it closes the socket.
#[derive(Debug)]
pub struct Connection(JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Send one HTTP/1.1 request over `io` and return the response head and body.
pub async fn exchange<S>(
    io: S,
    request: Request<Full<Bytes>>,
) -> Result<(Response<Incoming>, Connection), hyper::Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
    let task = tokio::spawn(async move {
        // A failed connection surfaces as an error on the response or its body.
        let _ = connection.await;
    });
    let response = sender.send_request(request).await?;
    Ok((response, Connection(task)))
}

/// Client for one EWP host.
#[derive(Debug, Clone)]
pub struct EwpClient {
    socket: PathBuf,
}

impl EwpClient {
    /// A client for the host listening on `socket`.
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
        }
    }

    /// The socket path this client connects to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    async fn call(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(Response<Incoming>, Connection), EwpError> {
        let stream =
            UnixStream::connect(&self.socket)
                .await
                .map_err(|source| EwpError::Connect {
                    path: self.socket.clone(),
                    source,
                })?;
        let mut builder = Request::builder()
            .method(method)
            .uri(format!("{EWP_PREFIX}{route}"))
            .header(header::HOST, "ewp");
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        let request = builder
            .body(Full::new(Bytes::from(body.unwrap_or_default())))
            .map_err(|error| EwpError::Decode(error.to_string()))?;
        Ok(exchange(stream, request).await?)
    }

    /// Send a request with a raw body and return the status and the whole body.
    pub async fn raw(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(StatusCode, Bytes), EwpError> {
        let (response, _connection) = self.call(method, route, body).await?;
        let status = response.status();
        let body = response.into_body().collect().await?.to_bytes();
        Ok((status, body))
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        route: &str,
        body: Option<Vec<u8>>,
    ) -> Result<T, EwpError> {
        let (status, body) = self.raw(method, route, body).await?;
        if !status.is_success() {
            return Err(status_error(status, &body));
        }
        serde_json::from_slice(&body).map_err(|error| EwpError::Decode(error.to_string()))
    }

    /// `GET /hello`.
    pub async fn hello(&self) -> Result<Hello, EwpError> {
        self.json(Method::GET, "/hello", None).await
    }

    /// `GET /memory`.
    pub async fn memory(&self) -> Result<Memory, EwpError> {
        self.json(Method::GET, "/memory", None).await
    }

    /// `POST /prepare`.
    pub async fn prepare(&self, request: &PrepareRequest) -> Result<PrepareResponse, EwpError> {
        self.json(Method::POST, "/prepare", Some(encode(request)?))
            .await
    }

    /// `POST /models/{id}/evict`.
    pub async fn evict(
        &self,
        model: &str,
        request: &EvictRequest,
    ) -> Result<EvictResponse, EwpError> {
        let route = format!("/models/{model}/evict");
        self.json(Method::POST, &route, Some(encode(request)?))
            .await
    }

    /// `POST /embeddings`.
    pub async fn embeddings(
        &self,
        request: &EmbeddingsRequest,
    ) -> Result<EmbeddingsResponse, EwpError> {
        self.json(Method::POST, "/embeddings", Some(encode(request)?))
            .await
    }

    /// `POST /rerank`.
    pub async fn rerank(&self, request: &RerankRequest) -> Result<RerankResponse, EwpError> {
        self.json(Method::POST, "/rerank", Some(encode(request)?))
            .await
    }

    /// `DELETE /generations/{id}`.
    pub async fn delete_generation(&self, id: &str) -> Result<(), EwpError> {
        let route = format!("/generations/{id}");
        let (status, body) = self.raw(Method::DELETE, &route, None).await?;
        if status != StatusCode::NO_CONTENT {
            return Err(status_error(status, &body));
        }
        Ok(())
    }

    /// `POST /generations`. Dropping the returned stream aborts the generation.
    pub async fn generate(
        &self,
        request: &GenerationRequest,
    ) -> Result<GenerationStream, EwpError> {
        let (response, connection) = self
            .call(Method::POST, "/generations", Some(encode(request)?))
            .await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.into_body().collect().await?.to_bytes();
            return Err(status_error(status, &body));
        }
        Ok(GenerationStream {
            body: response.into_body(),
            _connection: connection,
            parser: SseParser::new(),
            ready: VecDeque::new(),
            terminal_seen: false,
            keepalives: 0,
        })
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, EwpError> {
    serde_json::to_vec(value).map_err(|error| EwpError::Decode(error.to_string()))
}

fn status_error(status: StatusCode, body: &[u8]) -> EwpError {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(parsed) => EwpError::Status {
            status: status.as_u16(),
            code: parsed.error.code,
            message: parsed.error.message,
        },
        Err(_) => EwpError::Status {
            status: status.as_u16(),
            code: "unknown".to_owned(),
            message: String::from_utf8_lossy(body).into_owned(),
        },
    }
}

/// The events of one generation, in order.
#[derive(Debug)]
pub struct GenerationStream {
    body: Incoming,
    _connection: Connection,
    parser: SseParser,
    ready: VecDeque<Event>,
    terminal_seen: bool,
    keepalives: u64,
}

impl GenerationStream {
    /// The next event; `Ok(None)` once the body ended after the terminal event.
    pub async fn next(&mut self) -> Result<Option<Event>, EwpError> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                if self.terminal_seen {
                    return Err(EwpError::Decode(format!(
                        "event '{}' after the terminal event",
                        event.name()
                    )));
                }
                self.terminal_seen = event.is_terminal();
                return Ok(Some(event));
            }
            let Some(frame) = self.body.frame().await else {
                return if self.terminal_seen {
                    Ok(None)
                } else {
                    Err(EwpError::HostDied)
                };
            };
            let Ok(data) = frame?.into_data() else {
                continue;
            };
            for item in self.parser.push(&data) {
                match item {
                    SseItem::Comment(_) => self.keepalives += 1,
                    SseItem::Event { event, data } => {
                        let decoded = Event::decode(&event, &data)
                            .map_err(|error| EwpError::Decode(format!("{event}: {error}")))?;
                        self.ready.extend(decoded);
                    }
                }
            }
        }
    }

    /// Number of keep-alive comments seen so far.
    pub fn keepalives(&self) -> u64 {
        self.keepalives
    }
}
```

`native/crates/omlx-ewp/src/lib.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Engine Worker Protocol v1: wire types, client, server helpers and a fake host.

pub mod client;
pub mod server;
pub mod sse;
pub mod types;

/// The JSON Schema of every EWP v1 message, as committed under `docs/ewp`.
pub const SCHEMA_JSON: &str = include_str!("../../../../docs/ewp/ewp-v1.schema.json");
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp`
Expected: `client` reports `test result: ok. 6 passed`; `schema` 4 passed and `sse` 3 passed as before.

- [ ] **Step 5: Lint**

Run: `cd native && cargo fmt -p omlx-ewp --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-ewp --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warning.

- [ ] **Step 6: Commit**

```bash
git add native/crates/omlx-ewp/src/lib.rs \
  native/crates/omlx-ewp/src/server.rs \
  native/crates/omlx-ewp/src/client.rs \
  native/crates/omlx-ewp/tests/client.rs
git commit -F - <<'EOF'
feat: add the EWP Unix-socket client and server helpers

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 3: Fake EWP host

**Model:** sonnet
**Chain:** contracts
**Depends on:** 2

**Files:**
- Create: `native/crates/omlx-ewp/src/fake.rs`
- Modify: `native/crates/omlx-ewp/src/lib.rs` (replace the whole file: adds `pub mod fake;`)
- Test: `native/crates/omlx-ewp/tests/fake.rs`

**Interfaces:**
- Consumes (Tasks 1 and 2): the wire types in `omlx_ewp::types`; `omlx_ewp::server::{error_response, event_frame, event_stream_response, bind}`; `omlx_ewp::client::{EwpClient, EwpError}` in the tests.
- Produces: `omlx_ewp::fake::{FAKE_LLM = "fake-llm", FAKE_EMBED = "fake-embed", FAKE_RERANK = "fake-rerank"}`; `Fault::{None, NoTerminal}` (`Default` is `None`); `FakeHost::new()`, `FakeHost::with_fault(Fault)`, `router(&self) -> axum::Router` (every route nested under `/_engine/v1`), `wait_dropped(&self, id: &str)` (resolves once the stream of generation `id` was dropped before its terminal event). Clones of a `FakeHost` share one state. Task 5's suite and `omlx-conform ewp-fake` use exactly these names.

Behaviour the tests pin (all deterministic):
- `hello`: `host: "fake"`, `pid` of the process, `mlx: "0.0.0"`, `families: ["fake"]`, capabilities `generations, prepare, memory, evict, embeddings, rerank`.
- A generation on `fake-llm` emits `queued`, then `loading` the first time (the model is then loaded until evicted), then one `out` per token with texts `t0`, ` t1`, ` t2`, ... and `new_token_ids: [n]`; `prompt_tokens` is the number of whitespace-separated words of the input; the last `out` has `finish_reason: "length"` at `max_tokens` (default 16). A 2 ms pause precedes each token.
- `fake-embed`/`fake-rerank` in a generation end with `error` code `invalid_request`; any other model with `model_not_found`, both with message `Model '<id>' cannot generate`.
- Refusals before the stream: malformed JSON, an id not matching `^[A-Za-z0-9._:-]{1,128}$`, empty chat messages or `max_tokens: 0` give 400 `invalid_request`; a live id gives 409 `duplicate_generation` with message `generation '<id>' is still running`.
- `DELETE` marks a live generation; its next token step emits the terminal `out` with `finish_reason: "abort"`, empty `new_text` and the tokens produced so far. Always 204.
- `prepare` joins the message contents with `\n`, `token_ids` are `0..prompt_tokens`; unknown model 404. `memory` lists `fake-embed`, `fake-llm`, `fake-rerank` in that order with 1000 estimated bytes, resident only when loaded, `leases == active ==` live generations on `fake-llm`. `evict` unloads `fake-llm` when no generation runs (`evicted: false` otherwise), 404 for unknown ids. `embeddings` gives `[len(text), 1.0]` per input; `rerank` scores `1/(rank+1)`, indices `0..top_n`. `config/apply` is 501 `unsupported`.
- `Fault::NoTerminal`: a generation that reaches `max_tokens` ends its body without the final `out`.

- [ ] **Step 1: Write the failing tests**

`native/crates/omlx-ewp/tests/fake.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The fake host through the client, over a Unix socket.

use std::path::PathBuf;

use axum::Router;
use http::{Method, StatusCode};
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::fake::{FAKE_EMBED, FAKE_LLM, FAKE_RERANK, FakeHost, Fault};
use omlx_ewp::server::bind;
use omlx_ewp::types::{
    EmbeddingsRequest, Event, EvictRequest, GenerationRequest, Input, Out, PrepareRequest, Queued,
    RerankRequest, Sampling,
};
use serde_json::json;
use tempfile::TempDir;

struct Served {
    client: EwpClient,
    _dir: TempDir,
}

fn serve(router: Router) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("ewp.sock");
    let listener = bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    Served {
        client: EwpClient::new(path),
        _dir: dir,
    }
}

fn request(id: &str, model: &str, max_tokens: u32) -> GenerationRequest {
    GenerationRequest {
        id: id.to_owned(),
        model: model.to_owned(),
        input: Input::Chat {
            messages: vec![json!({"role": "user", "content": "hello big world"})],
            tools: None,
            chat_template_kwargs: None,
        },
        sampling: Sampling {
            max_tokens: Some(max_tokens),
            ..Sampling::default()
        },
    }
}

async fn collect(client: &EwpClient, request: &GenerationRequest) -> Vec<Event> {
    let mut stream = client.generate(request).await.unwrap();
    let mut events = Vec::new();
    while let Some(event) = stream.next().await.unwrap() {
        events.push(event);
    }
    events
}

fn out(event: &Event) -> &Out {
    match event {
        Event::Out(out) => out,
        other => panic!("expected out, got {other:?}"),
    }
}

#[tokio::test]
async fn hello_reports_the_fake_host() {
    let served = serve(FakeHost::new().router());
    let hello = served.client.hello().await.unwrap();
    assert_eq!(hello.ewp, 1);
    assert_eq!(hello.host, "fake");
    assert_eq!(hello.pid, std::process::id());
    assert_eq!(
        hello.capabilities,
        [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank"
        ]
    );
}

#[tokio::test]
async fn generation_yields_ordered_events_and_one_terminal() {
    let served = serve(FakeHost::new().router());
    let events = collect(&served.client, &request("g1", FAKE_LLM, 3)).await;
    let names: Vec<&str> = events.iter().map(Event::name).collect();
    assert_eq!(names, ["queued", "loading", "out", "out", "out"]);
    assert_eq!(
        events[0],
        Event::Queued(Queued {
            id: "g1".to_owned(),
            model: FAKE_LLM.to_owned()
        })
    );
    let text: String = events[2..]
        .iter()
        .map(|e| out(e).new_text.as_str())
        .collect();
    assert_eq!(text, "t0 t1 t2");
    let last = out(&events[4]);
    assert_eq!(
        (last.finished, last.finish_reason.as_deref()),
        (true, Some("length"))
    );
    assert_eq!((last.prompt_tokens, last.completion_tokens), (3, 3));
    assert_eq!(last.new_token_ids, Some(vec![2]));
    assert_eq!(out(&events[2]).finish_reason, None);

    let again = collect(&served.client, &request("g2", FAKE_LLM, 1)).await;
    let names: Vec<&str> = again.iter().map(Event::name).collect();
    assert_eq!(names, ["queued", "out"]);
}

#[tokio::test]
async fn unknown_model_ends_with_an_error_event() {
    let served = serve(FakeHost::new().router());
    let events = collect(&served.client, &request("g1", "nope", 3)).await;
    assert_eq!(events.len(), 2);
    match &events[1] {
        Event::Error(error) => {
            assert_eq!(error.code, "model_not_found");
            assert_eq!(error.message, "Model 'nope' cannot generate");
        }
        other => panic!("expected error, got {other:?}"),
    }
}

#[tokio::test]
async fn refusals_before_the_stream_are_status_errors() {
    let served = serve(FakeHost::new().router());
    let bad_id = served
        .client
        .generate(&request("has space", FAKE_LLM, 3))
        .await
        .unwrap_err();
    match bad_id {
        EwpError::Status { status, code, .. } => {
            assert_eq!((status, code.as_str()), (400, "invalid_request"));
        }
        other => panic!("expected status error, got {other:?}"),
    }
    let (status, body) = served
        .client
        .raw(Method::POST, "/generations", Some(b"{not json".to_vec()))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");

    let mut live = served
        .client
        .generate(&request("dup", FAKE_LLM, 1024))
        .await
        .unwrap();
    assert_eq!(live.next().await.unwrap().unwrap().name(), "queued");
    let duplicate = served
        .client
        .generate(&request("dup", FAKE_LLM, 1))
        .await
        .unwrap_err();
    match duplicate {
        EwpError::Status {
            status,
            code,
            message,
        } => {
            assert_eq!((status, code.as_str()), (409, "duplicate_generation"));
            assert_eq!(message, "generation 'dup' is still running");
        }
        other => panic!("expected status error, got {other:?}"),
    }
}

#[tokio::test]
async fn delete_ends_the_stream_with_an_abort_terminal() {
    let served = serve(FakeHost::new().router());
    served
        .client
        .delete_generation("never-started")
        .await
        .unwrap();
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 1024))
        .await
        .unwrap();
    let mut produced = 0;
    let mut terminal = None;
    while let Some(event) = stream.next().await.unwrap() {
        if let Event::Out(out) = event {
            if out.finished {
                terminal = Some(out);
            } else {
                produced += 1;
                if produced == 1 {
                    served.client.delete_generation("g1").await.unwrap();
                    served.client.delete_generation("g1").await.unwrap();
                }
            }
        }
    }
    let terminal = terminal.unwrap();
    assert_eq!(terminal.finish_reason.as_deref(), Some("abort"));
    assert_eq!(terminal.new_text, "");
    assert!(produced < 1024, "abort came after {produced} tokens");
    assert_eq!(terminal.completion_tokens, produced);
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!((row.leases, row.active, row.loaded), (0, 0, true));
}

#[tokio::test]
async fn dropping_the_stream_aborts_the_generation() {
    let host = FakeHost::new();
    let served = serve(host.router());
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 1024))
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().name(), "queued");
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!(row.active, 1);
    drop(stream);
    host.wait_dropped("g1").await;
    let memory = served.client.memory().await.unwrap();
    let row = memory.models.iter().find(|row| row.id == FAKE_LLM).unwrap();
    assert_eq!((row.leases, row.active), (0, 0));
}

#[tokio::test]
async fn a_stream_without_terminal_event_is_a_dead_host() {
    let served = serve(FakeHost::with_fault(Fault::NoTerminal).router());
    let mut stream = served
        .client
        .generate(&request("g1", FAKE_LLM, 2))
        .await
        .unwrap();
    let mut names = Vec::new();
    let error = loop {
        match stream.next().await {
            Ok(Some(event)) => names.push(event.name()),
            Ok(None) => panic!("stream ended cleanly"),
            Err(error) => break error,
        }
    };
    assert_eq!(names, ["queued", "loading", "out"]);
    assert!(matches!(error, EwpError::HostDied), "{error:?}");
}

#[tokio::test]
async fn unary_routes_round_trip() {
    let served = serve(FakeHost::new().router());
    let prepared = served
        .client
        .prepare(&PrepareRequest {
            model: FAKE_LLM.to_owned(),
            input: request("p", FAKE_LLM, 1).input,
        })
        .await
        .unwrap();
    assert_eq!(prepared.prompt, "hello big world");
    assert_eq!(prepared.prompt_tokens, 3);
    assert_eq!(prepared.token_ids, [0, 1, 2]);

    let memory = served.client.memory().await.unwrap();
    let ids: Vec<&str> = memory.models.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, [FAKE_EMBED, FAKE_LLM, FAKE_RERANK]);
    assert_eq!(memory.resident_bytes, 0);

    collect(&served.client, &request("g1", FAKE_LLM, 1)).await;
    assert_eq!(served.client.memory().await.unwrap().resident_bytes, 1000);
    let evicted = served
        .client
        .evict(FAKE_LLM, &EvictRequest::default())
        .await
        .unwrap();
    assert_eq!((evicted.id.as_str(), evicted.evicted), (FAKE_LLM, true));
    assert_eq!(served.client.memory().await.unwrap().resident_bytes, 0);
    let missing = served
        .client
        .evict("nope", &EvictRequest::default())
        .await
        .unwrap_err();
    assert!(
        matches!(missing, EwpError::Status { status: 404, .. }),
        "{missing:?}"
    );

    let embedded = served
        .client
        .embeddings(&EmbeddingsRequest {
            model: FAKE_EMBED.to_owned(),
            input: vec!["a b".to_owned(), "c".to_owned()],
        })
        .await
        .unwrap();
    assert_eq!(embedded.embeddings, [[3.0, 1.0], [1.0, 1.0]]);
    assert_eq!((embedded.total_tokens, embedded.dimensions), (3, 2));

    let ranked = served
        .client
        .rerank(&RerankRequest {
            model: FAKE_RERANK.to_owned(),
            query: "q".to_owned(),
            documents: vec!["a".to_owned(), "b".to_owned(), "c d".to_owned()],
            top_n: Some(2),
        })
        .await
        .unwrap();
    assert_eq!(ranked.scores, [1.0, 0.5, 1.0 / 3.0]);
    assert_eq!(ranked.indices, [0, 1]);
    assert_eq!(ranked.total_tokens, 4);

    let (status, _) = served
        .client
        .raw(Method::POST, "/config/apply", Some(b"{}".to_vec()))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp --test fake`
Expected: FAIL to compile with `error[E0432]: unresolved import` for `omlx_ewp::fake`.

- [ ] **Step 3: Implement the fake host and export it**

`native/crates/omlx-ewp/src/fake.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! A deterministic EWP host without a model, for tests and `omlx-conform ewp-fake`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::stream;
use http::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::watch;

use crate::server::{error_response, event_frame, event_stream_response};
use crate::types::{
    EWP_PREFIX, EWP_VERSION, EmbeddingsRequest, EmbeddingsResponse, ErrorInfo, Event, EvictRequest,
    EvictResponse, GenerationRequest, Hello, Input, Loading, Memory, ModelRow, Out, PrepareRequest,
    PrepareResponse, Queued, RerankRequest, RerankResponse,
};

/// The generation model of the fake host.
pub const FAKE_LLM: &str = "fake-llm";
/// The embedding model of the fake host.
pub const FAKE_EMBED: &str = "fake-embed";
/// The rerank model of the fake host.
pub const FAKE_RERANK: &str = "fake-rerank";

const DEFAULT_MAX_TOKENS: u32 = 16;
const MODEL_BYTES: u64 = 1000;
/// Pause before each token, so that a client can act while a generation runs.
const TOKEN_INTERVAL: Duration = Duration::from_millis(2);

/// A protocol violation the fake host commits on purpose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fault {
    /// Follow the protocol.
    #[default]
    None,
    /// End a generation that reaches `max_tokens` without its terminal event.
    NoTerminal,
}

#[derive(Debug, Default)]
struct Inner {
    loaded: bool,
    live: HashSet<String>,
    abort_requested: HashSet<String>,
}

#[derive(Debug)]
struct Shared {
    fault: Fault,
    inner: Mutex<Inner>,
    dropped: watch::Sender<Vec<String>>,
}

impl Shared {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The fake host. Clones share one state.
#[derive(Debug, Clone)]
pub struct FakeHost {
    shared: Arc<Shared>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHost {
    /// A host that follows the protocol.
    pub fn new() -> Self {
        Self::with_fault(Fault::None)
    }

    /// A host that commits `fault`.
    pub fn with_fault(fault: Fault) -> Self {
        Self {
            shared: Arc::new(Shared {
                fault,
                inner: Mutex::new(Inner::default()),
                dropped: watch::Sender::new(Vec::new()),
            }),
        }
    }

    /// The routes of the host, under `/_engine/v1`.
    pub fn router(&self) -> Router {
        let routes = Router::new()
            .route("/hello", get(hello))
            .route("/generations", post(generations))
            .route("/generations/{id}", delete(delete_generation))
            .route("/prepare", post(prepare))
            .route("/memory", get(memory))
            .route("/models/{id}/evict", post(evict))
            .route("/embeddings", post(embeddings))
            .route("/rerank", post(rerank))
            .route("/config/apply", post(config_apply))
            .with_state(self.shared.clone());
        Router::new().nest(EWP_PREFIX, routes)
    }

    /// Wait until the stream of generation `id` was dropped before its terminal event.
    pub async fn wait_dropped(&self, id: &str) {
        let mut dropped = self.shared.dropped.subscribe();
        // The sender lives in `self`, so the channel cannot close while we wait.
        let _ = dropped
            .wait_for(|ids| ids.iter().any(|seen| seen == id))
            .await;
    }
}

fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|error| {
        error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &error.to_string(),
        )
    })
}

fn invalid(message: &str) -> Response {
    error_response(StatusCode::BAD_REQUEST, "invalid_request", message)
}

fn word_count(input: &Input) -> u64 {
    let count = |text: &str| text.split_whitespace().count() as u64;
    match input {
        Input::Chat { messages, .. } => messages
            .iter()
            .filter_map(|message| message.get("content").and_then(Value::as_str))
            .map(count)
            .sum(),
        Input::Completion { prompt } => count(prompt),
    }
}

async fn hello() -> Json<Hello> {
    Json(Hello {
        ewp: EWP_VERSION,
        host: "fake".to_owned(),
        pid: std::process::id(),
        mlx: "0.0.0".to_owned(),
        families: vec!["fake".to_owned()],
        capabilities: [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank",
        ]
        .map(str::to_owned)
        .to_vec(),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Queued,
    Loading,
    Tokens,
    Failed(&'static str),
    Done,
}

struct Run {
    shared: Arc<Shared>,
    request: GenerationRequest,
    prompt_tokens: u64,
    max_tokens: u64,
    produced: u64,
    phase: Phase,
}

impl Run {
    fn step(&mut self) -> Option<Event> {
        let model = self.request.model.clone();
        match self.phase {
            Phase::Queued => {
                self.phase = match model.as_str() {
                    FAKE_LLM if self.shared.inner().loaded => Phase::Tokens,
                    FAKE_LLM => Phase::Loading,
                    FAKE_EMBED | FAKE_RERANK => Phase::Failed("invalid_request"),
                    _ => Phase::Failed("model_not_found"),
                };
                Some(Event::Queued(Queued {
                    id: self.request.id.clone(),
                    model,
                }))
            }
            Phase::Loading => {
                self.shared.inner().loaded = true;
                self.phase = Phase::Tokens;
                Some(Event::Loading(Loading { model }))
            }
            Phase::Failed(code) => {
                self.phase = Phase::Done;
                Some(Event::Error(ErrorInfo {
                    code: code.to_owned(),
                    message: format!("Model '{model}' cannot generate"),
                }))
            }
            Phase::Tokens => Some(Event::Out(self.token()?)),
            Phase::Done => None,
        }
    }

    fn token(&mut self) -> Option<Out> {
        let aborted = self
            .shared
            .inner()
            .abort_requested
            .contains(&self.request.id);
        let mut out = Out {
            new_text: String::new(),
            finished: true,
            finish_reason: Some("abort".to_owned()),
            prompt_tokens: self.prompt_tokens,
            completion_tokens: self.produced,
            cached_tokens: 0,
            tool_calls: None,
            new_token_ids: None,
        };
        if !aborted {
            let separator = if self.produced == 0 { "" } else { " " };
            out.new_text = format!("{separator}t{}", self.produced);
            out.new_token_ids = Some(vec![self.produced as u32]);
            self.produced += 1;
            out.completion_tokens = self.produced;
            out.finished = self.produced == self.max_tokens;
            out.finish_reason = out.finished.then(|| "length".to_owned());
        }
        if out.finished {
            self.phase = Phase::Done;
            if !aborted && self.shared.fault == Fault::NoTerminal {
                return None;
            }
        }
        Some(out)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let mut inner = self.shared.inner();
        inner.live.remove(&self.request.id);
        inner.abort_requested.remove(&self.request.id);
        drop(inner);
        if self.phase != Phase::Done {
            self.shared
                .dropped
                .send_modify(|ids| ids.push(self.request.id.clone()));
        }
    }
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

async fn generations(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let request: GenerationRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if !valid_id(&request.id) {
        return invalid("id: must match ^[A-Za-z0-9._:-]{1,128}$");
    }
    if matches!(&request.input, Input::Chat { messages, .. } if messages.is_empty()) {
        return invalid("input.messages: must not be empty");
    }
    let max_tokens = request.sampling.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    if max_tokens == 0 {
        return invalid("sampling.max_tokens: must be at least 1");
    }
    if !shared.inner().live.insert(request.id.clone()) {
        return error_response(
            StatusCode::CONFLICT,
            "duplicate_generation",
            &format!("generation '{}' is still running", request.id),
        );
    }
    let run = Run {
        prompt_tokens: word_count(&request.input),
        max_tokens: u64::from(max_tokens),
        produced: 0,
        phase: Phase::Queued,
        shared,
        request,
    };
    event_stream_response(stream::unfold(run, |mut run| async move {
        if run.phase == Phase::Tokens {
            tokio::time::sleep(TOKEN_INTERVAL).await;
        }
        let frame = event_frame(&run.step()?).ok()?;
        Some((frame, run))
    }))
}

async fn delete_generation(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
) -> StatusCode {
    let mut inner = shared.inner();
    if inner.live.contains(&id) {
        inner.abort_requested.insert(id);
    }
    StatusCode::NO_CONTENT
}

async fn prepare(body: Bytes) -> Response {
    let request: PrepareRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_LLM {
        return error_response(
            StatusCode::NOT_FOUND,
            "model_not_found",
            &format!("Model '{}' not found", request.model),
        );
    }
    let Input::Chat { messages, .. } = &request.input else {
        return invalid("input.type: must be chat");
    };
    let prompt = messages
        .iter()
        .filter_map(|message| message.get("content").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let prompt_tokens = word_count(&request.input);
    Json(PrepareResponse {
        prompt,
        prompt_tokens,
        token_ids: (0..prompt_tokens as u32).collect(),
    })
    .into_response()
}

async fn memory(State(shared): State<Arc<Shared>>) -> Json<Memory> {
    let inner = shared.inner();
    let active = inner.live.len() as u32;
    let row = |id: &str, loaded: bool, active: u32| ModelRow {
        id: id.to_owned(),
        loaded,
        loading: false,
        pinned: false,
        estimated_bytes: MODEL_BYTES,
        resident_bytes: if loaded { MODEL_BYTES } else { 0 },
        leases: active,
        active,
    };
    Json(Memory {
        resident_bytes: if inner.loaded { MODEL_BYTES } else { 0 },
        reserved_bytes: 0,
        models: vec![
            row(FAKE_EMBED, false, 0),
            row(FAKE_LLM, inner.loaded, active),
            row(FAKE_RERANK, false, 0),
        ],
    })
}

async fn evict(State(shared): State<Arc<Shared>>, Path(id): Path<String>, body: Bytes) -> Response {
    let body = if body.is_empty() {
        Bytes::from_static(b"{}")
    } else {
        body
    };
    if let Err(response) = parse::<EvictRequest>(&body) {
        return response;
    }
    if ![FAKE_LLM, FAKE_EMBED, FAKE_RERANK].contains(&id.as_str()) {
        return error_response(
            StatusCode::NOT_FOUND,
            "model_not_found",
            &format!("Model '{id}' not found"),
        );
    }
    let mut inner = shared.inner();
    let evicted = inner.live.is_empty() || id != FAKE_LLM;
    if evicted && id == FAKE_LLM {
        inner.loaded = false;
    }
    Json(EvictResponse { id, evicted }).into_response()
}

async fn embeddings(body: Bytes) -> Response {
    let request: EmbeddingsRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_EMBED {
        return invalid(&format!(
            "Model '{}' is not an embedding model",
            request.model
        ));
    }
    let embeddings = request
        .input
        .iter()
        .map(|text| vec![text.len() as f64, 1.0])
        .collect();
    let total_tokens = request
        .input
        .iter()
        .map(|text| text.split_whitespace().count() as u64)
        .sum();
    Json(EmbeddingsResponse {
        embeddings,
        total_tokens,
        dimensions: 2,
    })
    .into_response()
}

async fn rerank(body: Bytes) -> Response {
    let request: RerankRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_RERANK {
        return invalid(&format!(
            "Model '{}' is not a reranker model",
            request.model
        ));
    }
    let count = request.documents.len() as u32;
    let kept = request.top_n.map_or(count, |top_n| top_n.min(count));
    Json(RerankResponse {
        scores: (0..count).map(|rank| 1.0 / f64::from(rank + 1)).collect(),
        indices: (0..kept).collect(),
        total_tokens: request
            .documents
            .iter()
            .map(|text| text.split_whitespace().count() as u64)
            .sum(),
    })
    .into_response()
}

async fn config_apply() -> Response {
    error_response(
        StatusCode::NOT_IMPLEMENTED,
        "unsupported",
        "config/apply is not implemented by this host",
    )
}
```

`native/crates/omlx-ewp/src/lib.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Engine Worker Protocol v1: wire types, client, server helpers and a fake host.

pub mod client;
pub mod fake;
pub mod server;
pub mod sse;
pub mod types;

/// The JSON Schema of every EWP v1 message, as committed under `docs/ewp`.
pub const SCHEMA_JSON: &str = include_str!("../../../../docs/ewp/ewp-v1.schema.json");
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp`
Expected: `fake` reports `test result: ok. 8 passed`; `client` 6, `schema` 4 and `sse` 3 passed.

- [ ] **Step 5: Lint**

Run: `cd native && cargo fmt -p omlx-ewp --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-ewp --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warning.

- [ ] **Step 6: Commit**

```bash
git add native/crates/omlx-ewp/src/lib.rs \
  native/crates/omlx-ewp/src/fake.rs \
  native/crates/omlx-ewp/tests/fake.rs
git commit -F - <<'EOF'
feat: add a deterministic fake EWP host

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 4: Golden format, masks and the semantic comparator

**Model:** sonnet
**Chain:** contracts
**Depends on:** 3

**Files:**
- Modify: `native/crates/omlx-conform/Cargo.toml` (add one dependency line)
- Create: `native/crates/omlx-conform/src/golden.rs`, `native/crates/omlx-conform/src/masks.rs`, `native/crates/omlx-conform/src/compare.rs`
- Modify: `native/crates/omlx-conform/src/lib.rs` (replace the whole file)
- Test: `native/crates/omlx-conform/tests/masks.rs`, `native/crates/omlx-conform/tests/compare.rs`, `native/crates/omlx-conform/tests/golden.rs`

**Interfaces:**
- Consumes (Task 1): `omlx_ewp::sse::{SseParser, SseItem}`.
- Produces:
  - `omlx_conform::golden`: `Payload { body: Option<String>, body_b64: Option<String> }` with `from_bytes(&[u8]) -> Payload` (UTF-8 text in `body`, anything else base64 in `body_b64`) and `to_bytes(&self) -> anyhow::Result<Vec<u8>>`; `RecordedRequest { method, target, headers: Vec<(String, String)>, payload }` and `RecordedResponse { status: u16, headers, payload, complete: bool }` (payload fields flattened; `complete` defaults to `true`); `Exchange { test: String, seq: u32, request, response }`; `parse_jsonl(text: &str, origin: &str) -> anyhow::Result<Vec<Exchange>>` (blank lines skipped, errors carry `<origin>:<line>`); `load(path: &Path) -> anyhow::Result<Vec<Exchange>>` (one file, or every `*.jsonl` of a directory in name order).
  - `omlx_conform::masks`: `MASKED = "<masked>"`; `Pattern::parse(&str) -> anyhow::Result<Pattern>` (JSON Pointer; a `*` segment matches every member or item; `~1` and `~0` unescaped) and `Pattern::visit(&self, &mut Value, &mut dyn FnMut(&str, &mut Value))`; `Masks::parse(text: &str) -> anyhow::Result<Masks>`, `Masks::select(&self, path: &str) -> Selection` (union of the rules whose `path` regex matches the whole request path), `Masks::header_rule(&self, name: &str) -> HeaderRule` (`Compare`, `Mask` = presence only, `Ignore`); `Selection::mask(&self, &mut Value)` and `Selection::take_deltas(&self, &mut Value) -> Vec<(String, String)>` (empties every matched string and returns `(pointer, text)` in pointer order).
  - `omlx_conform::compare::compare(masks: &Masks, path: &str, golden: &RecordedResponse, golden_body: &[u8], actual: &RecordedResponse, actual_body: &[u8]) -> Vec<String>` (empty when conformant).

The masks file format (version 1) is fixed here and used by Tasks 5, 7 and 9:

```json
{"version": 1, "ignore_response_headers": ["date"], "mask_response_headers": ["x-omlx-request-id"],
 "rules": [{"path": "<regex over the request path>", "json": ["<pointer>"], "delta": ["<pointer>"]}]}
```

Unknown members are refused. Comparison rules (design section 11): status first; headers by lower-cased name with all values in order, except masked (presence only) and ignored ones; when the golden is incomplete (the test stopped reading) only the head is compared; `text/event-stream` bodies are parsed into events, masked, and adjacent events with the same name and the same JSON skeleton after taking out the delta strings are folded by concatenating their deltas, so a different chunking of the same text is equal; other JSON bodies are compared after masking, key order included (`key order differs`); anything else byte for byte. Difference texts are exactly those the tests assert; Task 9's mutation test depends on the stream text form `stream event <i> (<name>): text at <pointer> golden "<text>" != actual "<text>"`.

- [ ] **Step 1: Write the failing tests**

`native/crates/omlx-conform/tests/masks.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Masks files: parsing, path selection, pointer patterns and header rules.

use omlx_conform::masks::{HeaderRule, MASKED, Masks, Pattern};
use serde_json::{Value, json};

const MASKS: &str = r#"{
  "version": 1,
  "ignore_response_headers": ["Date"],
  "mask_response_headers": ["x-omlx-request-id"],
  "rules": [
    {"path": "/v1/chat/completions", "json": ["/id", "/choices/*/message/tool_calls/*/id"],
     "delta": ["/choices/*/delta/content"]},
    {"path": "/v1/responses(/.*)?", "json": ["/id"]}
  ]
}"#;

fn visited(pattern: &str, mut value: Value) -> Vec<String> {
    let mut seen = Vec::new();
    Pattern::parse(pattern)
        .unwrap()
        .visit(&mut value, &mut |pointer, _| seen.push(pointer.to_owned()));
    seen
}

#[test]
fn star_segments_match_every_member_and_item() {
    let value = json!({"a": [{"b": 1}, {"c": 2}, {"b": 3}], "a/x": {"b": 4}});
    assert_eq!(visited("/a/*/b", value.clone()), ["/a/0/b", "/a/2/b"]);
    assert_eq!(visited("/a/1", value.clone()), ["/a/1"]);
    assert_eq!(visited("/a~1x/b", value.clone()), ["/a/x/b"]);
    assert_eq!(visited("", value.clone()), [""]);
    assert_eq!(visited("/missing/*", value), Vec::<String>::new());
    assert_eq!(
        Pattern::parse("a/b").unwrap_err().to_string(),
        "pointer pattern 'a/b' must start with '/'"
    );
}

#[test]
fn rules_select_by_whole_path_and_mask_present_fields() {
    let masks = Masks::parse(MASKS).unwrap();
    let mut body = json!({
        "id": "chatcmpl-1",
        "choices": [{"message": {"content": "x", "tool_calls": [{"id": "call_1", "type": "function"}]}}]
    });
    masks.select("/v1/chat/completions").mask(&mut body);
    assert_eq!(
        body,
        json!({
            "id": MASKED,
            "choices": [{"message": {"content": "x", "tool_calls": [{"id": MASKED, "type": "function"}]}}]
        })
    );
    let mut untouched = json!({"id": "x"});
    masks
        .select("/v1/chat/completions/extra")
        .mask(&mut untouched);
    masks.select("/v1/chat").mask(&mut untouched);
    assert_eq!(untouched, json!({"id": "x"}));
    let mut nested = json!({"id": "resp_1"});
    masks.select("/v1/responses/resp_1").mask(&mut nested);
    assert_eq!(nested, json!({"id": MASKED}));
}

#[test]
fn deltas_are_taken_out_in_pointer_order() {
    let masks = Masks::parse(MASKS).unwrap();
    let mut chunk = json!({"choices": [
        {"index": 0, "delta": {"content": "Hi"}},
        {"index": 1, "delta": {"content": "Yo", "role": "assistant"}},
        {"index": 2, "delta": {"content": null}}
    ]});
    let deltas = masks.select("/v1/chat/completions").take_deltas(&mut chunk);
    assert_eq!(
        deltas,
        [
            ("/choices/0/delta/content".to_owned(), "Hi".to_owned()),
            ("/choices/1/delta/content".to_owned(), "Yo".to_owned()),
        ]
    );
    assert_eq!(
        chunk["choices"][1]["delta"],
        json!({"content": "", "role": "assistant"})
    );
    assert_eq!(chunk["choices"][2]["delta"], json!({"content": null}));
}

#[test]
fn header_names_are_case_insensitive() {
    let masks = Masks::parse(MASKS).unwrap();
    assert_eq!(masks.header_rule("date"), HeaderRule::Ignore);
    assert_eq!(masks.header_rule("x-omlx-request-id"), HeaderRule::Mask);
    assert_eq!(masks.header_rule("content-type"), HeaderRule::Compare);
}

#[test]
fn malformed_masks_files_are_refused() {
    let version = MASKS.replace("\"version\": 1", "\"version\": 2");
    assert_eq!(
        Masks::parse(&version).unwrap_err().to_string(),
        "unsupported masks version 2"
    );
    let unknown = MASKS.replace("\"rules\"", "\"rulez\"");
    assert!(Masks::parse(&unknown).is_err());
    let regex = MASKS.replace("/v1/responses(/.*)?", "/v1/(");
    assert_eq!(
        Masks::parse(&regex).unwrap_err().to_string(),
        "rule path '/v1/('"
    );
}
```

`native/crates/omlx-conform/tests/compare.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The comparator: exact unary bodies after masking, meaning-level streams.

use omlx_conform::compare::compare;
use omlx_conform::golden::{Payload, RecordedResponse};
use omlx_conform::masks::Masks;

const MASKS: &str = r#"{
  "version": 1,
  "ignore_response_headers": ["date"],
  "mask_response_headers": ["content-length", "x-omlx-request-id"],
  "rules": [
    {"path": "/v1/chat/completions", "json": ["/id", "/created"],
     "delta": ["/choices/*/delta/content"]}
  ]
}"#;
const CHAT: &str = "/v1/chat/completions";

fn response(
    status: u16,
    content_type: &str,
    extra: &[(&str, &str)],
    body: &str,
) -> RecordedResponse {
    let mut headers = vec![("content-type".to_owned(), content_type.to_owned())];
    headers.extend(
        extra
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned())),
    );
    RecordedResponse {
        status,
        headers,
        payload: Payload::from_bytes(body.as_bytes()),
        complete: true,
    }
}

fn json(body: &str) -> RecordedResponse {
    response(200, "application/json", &[], body)
}

fn sse(body: &str) -> RecordedResponse {
    response(200, "text/event-stream; charset=utf-8", &[], body)
}

fn diff(path: &str, golden: &RecordedResponse, actual: &RecordedResponse) -> Vec<String> {
    let masks = Masks::parse(MASKS).unwrap();
    compare(
        &masks,
        path,
        golden,
        &golden.payload.to_bytes().unwrap(),
        actual,
        &actual.payload.to_bytes().unwrap(),
    )
}

fn chunk(id: &str, content: &str) -> String {
    format!(
        "data: {{\"id\":\"{id}\",\"created\":1,\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{content}\"}}}}]}}\n\n"
    )
}

#[test]
fn masked_fields_and_headers_do_not_count() {
    let golden = response(
        200,
        "application/json",
        &[
            ("date", "a"),
            ("content-length", "30"),
            ("x-omlx-request-id", "1"),
        ],
        r#"{"id":"chatcmpl-1","created":5,"model":"m"}"#,
    );
    let actual = response(
        200,
        "application/json",
        &[("content-length", "31"), ("x-omlx-request-id", "2")],
        r#"{"id":"chatcmpl-22","created":6,"model":"m"}"#,
    );
    assert_eq!(diff(CHAT, &golden, &actual), Vec::<String>::new());
}

#[test]
fn unary_differences_name_the_field() {
    let golden = json(r#"{"id":"a","usage":{"total_tokens":3},"choices":[1,2]}"#);
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":4},"choices":[1,2]}"#)
        ),
        ["body /usage/total_tokens: golden 3 != actual 4"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1]}"#)
        ),
        ["body /choices: golden has 2 items, actual has 1"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"usage":{"total_tokens":3},"id":"b","choices":[1,2]}"#)
        ),
        ["body key order differs"]
    );
    assert_eq!(
        diff(
            CHAT,
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1,2],"x":0}"#)
        ),
        ["body /x: missing in golden"]
    );
    assert_eq!(
        diff(
            "/other",
            &golden,
            &json(r#"{"id":"b","usage":{"total_tokens":3},"choices":[1,2]}"#)
        ),
        [r#"body /id: golden "a" != actual "b""#]
    );
}

#[test]
fn status_headers_and_raw_bodies_are_compared() {
    let golden = response(
        503,
        "text/plain",
        &[("retry-after", "5"), ("content-length", "4")],
        "busy",
    );
    let actual = response(200, "text/plain", &[("retry-after", "6")], "idle");
    assert_eq!(
        diff("/x", &golden, &actual),
        [
            "status: golden 503 != actual 200",
            r#"header content-length: golden Some(["4"]) != actual None"#,
            r#"header retry-after: golden Some(["5"]) != actual Some(["6"])"#,
            r#"body: golden "busy" != actual "idle""#,
        ]
    );
}

#[test]
fn an_incomplete_golden_compares_only_the_head() {
    let mut golden = sse(&chunk("a", "Hel"));
    golden.complete = false;
    let actual = sse(&format!("{}{}", chunk("b", "Hello"), chunk("b", " world")));
    assert_eq!(diff(CHAT, &golden, &actual), Vec::<String>::new());
}

#[test]
fn streams_compare_concatenated_text_not_chunking() {
    let golden = sse(&format!(
        "{}{}{}data: [DONE]\n\n",
        chunk("a", "Hi"),
        chunk("a", " the"),
        chunk("a", "re")
    ));
    let rechunked = sse(&format!(
        "{}{}data: [DONE]\n\n",
        chunk("b", "Hi th"),
        chunk("b", "ere")
    ));
    assert_eq!(diff(CHAT, &golden, &rechunked), Vec::<String>::new());
    let changed = sse(&format!("{}data: [DONE]\n\n", chunk("b", "Ho there")));
    assert_eq!(
        diff(CHAT, &golden, &changed),
        [
            r#"stream event 0 (message): text at /choices/0/delta/content golden "Hi there" != actual "Ho there""#
        ]
    );
    let truncated = sse(&chunk("b", "Hi there"));
    assert_eq!(
        diff(CHAT, &golden, &truncated),
        ["stream: golden has 2 events, actual has 1"]
    );
}

#[test]
fn structural_stream_events_must_match() {
    let golden = sse(&format!(
        "{}data: {{\"id\":\"a\",\"created\":1,\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
        chunk("a", "x")
    ));
    let actual = sse(&format!(
        "{}data: {{\"id\":\"b\",\"created\":2,\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"length\"}}]}}\n\n",
        chunk("b", "x")
    ));
    assert_eq!(
        diff(CHAT, &golden, &actual),
        [r#"stream event 1 (message): /choices/0/finish_reason: golden "stop" != actual "length""#]
    );
    let named = sse("event: ping\ndata: {}\n\n");
    let renamed = sse("event: pong\ndata: {}\n\n");
    assert_eq!(
        diff(CHAT, &named, &renamed),
        ["stream event 0 (ping): event name golden ping != actual pong"]
    );
}
```

`native/crates/omlx-conform/tests/golden.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The golden JSONL format.

use omlx_conform::golden::{self, Payload};

const LINE: &str = r#"{"test":"t.py::a","seq":0,"request":{"method":"GET","target":"/health","headers":[["host","testserver"]],"body":""},"response":{"status":200,"headers":[["content-type","application/json"]],"body":"{}"}}"#;

#[test]
fn payloads_keep_text_as_text_and_bytes_as_base64() {
    let text = Payload::from_bytes(b"hello");
    assert_eq!(
        (text.body.as_deref(), text.body_b64.as_deref()),
        (Some("hello"), None)
    );
    let binary = Payload::from_bytes(&[0xff, 0x00]);
    assert_eq!(
        (binary.body.as_deref(), binary.body_b64.as_deref()),
        (None, Some("/wA="))
    );
    assert_eq!(binary.to_bytes().unwrap(), [0xff, 0x00]);
    assert_eq!(Payload::default().to_bytes().unwrap(), Vec::<u8>::new());
    let both = Payload {
        body: Some("a".to_owned()),
        body_b64: Some("YQ==".to_owned()),
    };
    assert_eq!(
        both.to_bytes().unwrap_err().to_string(),
        "both body and body_b64 are present"
    );
}

#[test]
fn a_line_without_complete_is_complete() {
    let exchanges = golden::parse_jsonl(&format!("{LINE}\n\n"), "x.jsonl").unwrap();
    assert_eq!(exchanges.len(), 1);
    let exchange = &exchanges[0];
    assert_eq!((exchange.test.as_str(), exchange.seq), ("t.py::a", 0));
    assert_eq!(
        exchange.request.headers,
        [("host".to_owned(), "testserver".to_owned())]
    );
    assert!(exchange.response.complete);
    let encoded = serde_json::to_string(exchange).unwrap();
    assert_eq!(golden::parse_jsonl(&encoded, "y").unwrap(), exchanges);
}

#[test]
fn errors_name_the_file_and_line() {
    let error = golden::parse_jsonl(&format!("{LINE}\n{{\"test\":1}}\n"), "g.jsonl").unwrap_err();
    assert_eq!(error.to_string(), "g.jsonl:2");
}

#[test]
fn a_directory_loads_jsonl_files_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("b.jsonl"),
        LINE.replace("t.py::a", "t.py::b"),
    )
    .unwrap();
    std::fs::write(dir.path().join("a.jsonl"), LINE).unwrap();
    std::fs::write(dir.path().join("masks.json"), "{}").unwrap();
    let tests: Vec<String> = golden::load(dir.path())
        .unwrap()
        .into_iter()
        .map(|exchange| exchange.test)
        .collect();
    assert_eq!(tests, ["t.py::a", "t.py::b"]);
    assert_eq!(
        golden::load(&dir.path().join("b.jsonl")).unwrap()[0].test,
        "t.py::b"
    );
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-conform --test masks --test compare --test golden`
Expected: FAIL to compile with `error[E0432]: unresolved import` for `omlx_conform::masks`, `omlx_conform::compare` and `omlx_conform::golden`.

- [ ] **Step 3: Add the dependency**

In `native/crates/omlx-conform/Cargo.toml`, under `[dependencies]`, add the line `base64.workspace = true` directly after `anyhow.workspace = true`.

- [ ] **Step 4: Implement the golden format, the masks and the comparator**

`native/crates/omlx-conform/src/golden.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The golden HTTP exchange format: one JSON object per line.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// A message body: `body` when it is UTF-8 text, `body_b64` otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_b64: Option<String>,
}

impl Payload {
    /// The payload that stores `bytes`.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self {
                body: Some(text.to_owned()),
                body_b64: None,
            },
            Err(_) => Self {
                body: None,
                body_b64: Some(STANDARD.encode(bytes)),
            },
        }
    }

    /// The stored bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        match (&self.body, &self.body_b64) {
            (Some(text), None) => Ok(text.clone().into_bytes()),
            (None, Some(encoded)) => STANDARD.decode(encoded).context("body_b64"),
            (None, None) => Ok(Vec::new()),
            (Some(_), Some(_)) => anyhow::bail!("both body and body_b64 are present"),
        }
    }
}

/// A recorded request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedRequest {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    #[serde(flatten)]
    pub payload: Payload,
}

fn complete_default() -> bool {
    true
}

/// A recorded response. `complete` is false when the client stopped reading early.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    #[serde(flatten)]
    pub payload: Payload,
    #[serde(default = "complete_default")]
    pub complete: bool,
}

/// One request with the response the reference server gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    pub test: String,
    pub seq: u32,
    pub request: RecordedRequest,
    pub response: RecordedResponse,
}

/// Parse a JSONL document; `origin` names it in errors.
pub fn parse_jsonl(text: &str, origin: &str) -> Result<Vec<Exchange>> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).with_context(|| format!("{origin}:{}", index + 1))
        })
        .collect()
}

/// Load one `.jsonl` file, or every `.jsonl` file of a directory in name order.
pub fn load(path: &Path) -> Result<Vec<Exchange>> {
    let mut files: Vec<PathBuf> = if path.is_dir() {
        std::fs::read_dir(path)
            .with_context(|| path.display().to_string())?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|file| file.extension().is_some_and(|ext| ext == "jsonl"))
            .collect()
    } else {
        vec![path.to_path_buf()]
    };
    files.sort();
    let mut exchanges = Vec::new();
    for file in files {
        let origin = file.display().to_string();
        let text = std::fs::read_to_string(&file).with_context(|| origin.clone())?;
        exchanges.extend(parse_jsonl(&text, &origin)?);
    }
    Ok(exchanges)
}
```

`native/crates/omlx-conform/src/masks.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Declared volatile fields: what the comparators ignore, mask or concatenate.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// The value a masked field is replaced with on both sides.
pub const MASKED: &str = "<masked>";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Any,
    Key(String),
}

/// A JSON Pointer in which a `*` segment matches every member or item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern(Vec<Segment>);

impl Pattern {
    /// Parse `/a/*/b`; the empty string addresses the whole document.
    pub fn parse(text: &str) -> Result<Self> {
        if text.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let Some(rest) = text.strip_prefix('/') else {
            bail!("pointer pattern '{text}' must start with '/'");
        };
        Ok(Self(
            rest.split('/')
                .map(|segment| match segment {
                    "*" => Segment::Any,
                    key => Segment::Key(key.replace("~1", "/").replace("~0", "~")),
                })
                .collect(),
        ))
    }

    /// Call `visit` with the concrete pointer and the value of every match.
    pub fn visit(&self, value: &mut Value, visit: &mut dyn FnMut(&str, &mut Value)) {
        walk(&self.0, value, &mut String::new(), visit);
    }
}

fn walk(
    segments: &[Segment],
    value: &mut Value,
    pointer: &mut String,
    visit: &mut dyn FnMut(&str, &mut Value),
) {
    let Some((segment, rest)) = segments.split_first() else {
        visit(pointer, value);
        return;
    };
    let length = pointer.len();
    let mut descend = |key: &str, child: &mut Value, pointer: &mut String| {
        pointer.push('/');
        pointer.push_str(key);
        walk(rest, child, pointer, visit);
        pointer.truncate(length);
    };
    match (segment, value) {
        (Segment::Any, Value::Object(map)) => {
            for (key, child) in map.iter_mut() {
                descend(key, child, pointer);
            }
        }
        (Segment::Any, Value::Array(items)) => {
            for (index, child) in items.iter_mut().enumerate() {
                descend(&index.to_string(), child, pointer);
            }
        }
        (Segment::Key(key), Value::Object(map)) => {
            if let Some(child) = map.get_mut(key) {
                descend(key, child, pointer);
            }
        }
        (Segment::Key(key), Value::Array(items)) => {
            if let Some(child) = key.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
                descend(key, child, pointer);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    path: String,
    #[serde(default)]
    json: Vec<String>,
    #[serde(default)]
    delta: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMasks {
    version: u32,
    ignore_response_headers: Vec<String>,
    mask_response_headers: Vec<String>,
    rules: Vec<RawRule>,
}

#[derive(Debug)]
struct Rule {
    path: Regex,
    json: Vec<Pattern>,
    delta: Vec<Pattern>,
}

/// How a response header takes part in a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderRule {
    /// Values must be equal.
    Compare,
    /// Only presence must be equal.
    Mask,
    /// The header is not compared.
    Ignore,
}

/// The patterns that apply to one request path.
#[derive(Debug, Default)]
pub struct Selection<'a> {
    json: Vec<&'a Pattern>,
    delta: Vec<&'a Pattern>,
}

impl Selection<'_> {
    /// Replace every masked field that is present with [`MASKED`].
    pub fn mask(&self, value: &mut Value) {
        for pattern in &self.json {
            pattern.visit(value, &mut |_, field| {
                *field = Value::String(MASKED.to_owned());
            });
        }
    }

    /// Empty every delta string and return them as (pointer, text) in pointer order.
    pub fn take_deltas(&self, value: &mut Value) -> Vec<(String, String)> {
        let mut taken = BTreeSet::new();
        for pattern in &self.delta {
            pattern.visit(value, &mut |pointer, field| {
                if let Value::String(text) = field {
                    taken.insert((pointer.to_owned(), std::mem::take(text)));
                }
            });
        }
        taken.into_iter().collect()
    }
}

/// A parsed masks file.
#[derive(Debug)]
pub struct Masks {
    ignore_headers: BTreeSet<String>,
    mask_headers: BTreeSet<String>,
    rules: Vec<Rule>,
}

impl Masks {
    /// Parse the text of a masks file (version 1).
    pub fn parse(text: &str) -> Result<Self> {
        let raw: RawMasks = serde_json::from_str(text).context("masks file")?;
        if raw.version != 1 {
            bail!("unsupported masks version {}", raw.version);
        }
        let patterns = |texts: &[String]| -> Result<Vec<Pattern>> {
            texts.iter().map(|text| Pattern::parse(text)).collect()
        };
        let rules = raw
            .rules
            .iter()
            .map(|rule| {
                Ok(Rule {
                    path: Regex::new(&format!("^(?:{})$", rule.path))
                        .with_context(|| format!("rule path '{}'", rule.path))?,
                    json: patterns(&rule.json)?,
                    delta: patterns(&rule.delta)?,
                })
            })
            .collect::<Result<Vec<Rule>>>()?;
        let lower = |names: Vec<String>| -> BTreeSet<String> {
            names.iter().map(|name| name.to_lowercase()).collect()
        };
        Ok(Self {
            ignore_headers: lower(raw.ignore_response_headers),
            mask_headers: lower(raw.mask_response_headers),
            rules,
        })
    }

    /// The union of the rules whose `path` matches the whole request path.
    pub fn select(&self, path: &str) -> Selection<'_> {
        let mut selection = Selection::default();
        for rule in self.rules.iter().filter(|rule| rule.path.is_match(path)) {
            selection.json.extend(&rule.json);
            selection.delta.extend(&rule.delta);
        }
        selection
    }

    /// How the response header `name` (lower case) is compared.
    pub fn header_rule(&self, name: &str) -> HeaderRule {
        if self.ignore_headers.contains(name) {
            HeaderRule::Ignore
        } else if self.mask_headers.contains(name) {
            HeaderRule::Mask
        } else {
            HeaderRule::Compare
        }
    }
}
```

`native/crates/omlx-conform/src/compare.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Compare a response with its golden: bytes for unary bodies, meaning for streams.

use std::collections::BTreeMap;

use omlx_ewp::sse::{SseItem, SseParser};
use serde_json::Value;

use crate::golden::RecordedResponse;
use crate::masks::{HeaderRule, Masks, Selection};

const SHOWN: usize = 200;

fn shorten(text: &str) -> String {
    if text.chars().count() <= SHOWN {
        return text.to_owned();
    }
    let head: String = text.chars().take(SHOWN).collect();
    format!("{head}...")
}

fn header_values(headers: &[(String, String)]) -> BTreeMap<String, Vec<&str>> {
    let mut values: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (name, value) in headers {
        values.entry(name.to_lowercase()).or_default().push(value);
    }
    values
}

fn compare_headers(
    masks: &Masks,
    golden: &RecordedResponse,
    actual: &RecordedResponse,
    out: &mut Vec<String>,
) {
    let golden = header_values(&golden.headers);
    let actual = header_values(&actual.headers);
    let names: std::collections::BTreeSet<&String> = golden.keys().chain(actual.keys()).collect();
    for name in names {
        let rule = masks.header_rule(name);
        let (want, got) = (golden.get(name), actual.get(name));
        let equal = match rule {
            HeaderRule::Ignore => true,
            HeaderRule::Mask => want.is_some() == got.is_some(),
            HeaderRule::Compare => want == got,
        };
        if !equal {
            out.push(format!("header {name}: golden {want:?} != actual {got:?}"));
        }
    }
}

fn first_difference(golden: &Value, actual: &Value, pointer: &mut String) -> Option<String> {
    match (golden, actual) {
        (Value::Object(want), Value::Object(got)) => {
            for (key, value) in want {
                let Some(other) = got.get(key) else {
                    return Some(format!("{pointer}/{key}: missing in actual"));
                };
                let length = pointer.len();
                pointer.push('/');
                pointer.push_str(key);
                let found = first_difference(value, other, pointer);
                pointer.truncate(length);
                if found.is_some() {
                    return found;
                }
            }
            got.keys()
                .find(|key| !want.contains_key(*key))
                .map(|key| format!("{pointer}/{key}: missing in golden"))
        }
        (Value::Array(want), Value::Array(got)) => {
            if want.len() != got.len() {
                return Some(format!(
                    "{pointer}: golden has {} items, actual has {}",
                    want.len(),
                    got.len()
                ));
            }
            want.iter()
                .zip(got)
                .enumerate()
                .find_map(|(index, (a, b))| {
                    let length = pointer.len();
                    pointer.push_str(&format!("/{index}"));
                    let found = first_difference(a, b, pointer);
                    pointer.truncate(length);
                    found
                })
        }
        _ if golden == actual => None,
        _ => Some(format!(
            "{pointer}: golden {} != actual {}",
            shorten(&golden.to_string()),
            shorten(&actual.to_string())
        )),
    }
}

/// The difference of two JSON documents, key order included, or `None`.
fn json_difference(golden: &Value, actual: &Value) -> Option<String> {
    if let Some(found) = first_difference(golden, actual, &mut String::new()) {
        return Some(found);
    }
    // Map equality ignores key order; the serialized text does not.
    let (want, got) = (golden.to_string(), actual.to_string());
    (want != got).then(|| "key order differs".to_owned())
}

#[derive(Debug, PartialEq)]
struct StreamEvent {
    name: String,
    skeleton: String,
    json: Option<Value>,
    deltas: Vec<(String, String)>,
}

/// Parse an SSE body into events with adjacent delta events folded together.
fn stream_events(body: &[u8], selection: &Selection<'_>) -> Vec<StreamEvent> {
    let mut parser = SseParser::new();
    let mut items = parser.push(body);
    items.extend(parser.push(b"\n\n"));
    let mut events: Vec<StreamEvent> = Vec::new();
    for item in items {
        let SseItem::Event { event, data } = item else {
            continue;
        };
        let mut next = match serde_json::from_str::<Value>(&data) {
            Ok(mut json) => {
                selection.mask(&mut json);
                let deltas = selection.take_deltas(&mut json);
                StreamEvent {
                    name: event,
                    skeleton: json.to_string(),
                    json: Some(json),
                    deltas,
                }
            }
            Err(_) => StreamEvent {
                name: event,
                skeleton: data,
                json: None,
                deltas: Vec::new(),
            },
        };
        match events.last_mut() {
            Some(last)
                if !next.deltas.is_empty()
                    && last.name == next.name
                    && last.skeleton == next.skeleton
                    && last.deltas.len() == next.deltas.len()
                    && last
                        .deltas
                        .iter()
                        .zip(&next.deltas)
                        .all(|(a, b)| a.0 == b.0) =>
            {
                for (kept, added) in last.deltas.iter_mut().zip(next.deltas.drain(..)) {
                    kept.1.push_str(&added.1);
                }
            }
            _ => events.push(next),
        }
    }
    events
}

fn compare_streams(selection: &Selection<'_>, golden: &[u8], actual: &[u8], out: &mut Vec<String>) {
    let golden = stream_events(golden, selection);
    let actual = stream_events(actual, selection);
    for (index, (want, got)) in golden.iter().zip(&actual).enumerate() {
        let difference = if want.name != got.name {
            Some(format!(
                "event name golden {} != actual {}",
                want.name, got.name
            ))
        } else if want.deltas != got.deltas {
            want.deltas
                .iter()
                .zip(&got.deltas)
                .find(|(a, b)| a != b)
                .map(|(a, b)| {
                    format!(
                        "text at {} golden {:?} != actual {:?}",
                        a.0,
                        shorten(&a.1),
                        shorten(&b.1)
                    )
                })
        } else {
            match (&want.json, &got.json) {
                (Some(a), Some(b)) => json_difference(a, b),
                _ if want.skeleton == got.skeleton => None,
                _ => Some(format!(
                    "data golden {:?} != actual {:?}",
                    shorten(&want.skeleton),
                    shorten(&got.skeleton)
                )),
            }
        };
        if let Some(difference) = difference {
            out.push(format!(
                "stream event {index} ({}): {difference}",
                want.name
            ));
            return;
        }
    }
    if golden.len() != actual.len() {
        out.push(format!(
            "stream: golden has {} events, actual has {}",
            golden.len(),
            actual.len()
        ));
    }
}

fn is_event_stream(response: &RecordedResponse) -> bool {
    response.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-type") && value.starts_with("text/event-stream")
    })
}

/// The differences between `actual` and `golden` for a request to `path`; empty when conformant.
pub fn compare(
    masks: &Masks,
    path: &str,
    golden: &RecordedResponse,
    golden_body: &[u8],
    actual: &RecordedResponse,
    actual_body: &[u8],
) -> Vec<String> {
    let mut out = Vec::new();
    if golden.status != actual.status {
        out.push(format!(
            "status: golden {} != actual {}",
            golden.status, actual.status
        ));
    }
    compare_headers(masks, golden, actual, &mut out);
    if !golden.complete {
        return out;
    }
    let selection = masks.select(path);
    if is_event_stream(golden) {
        compare_streams(&selection, golden_body, actual_body, &mut out);
        return out;
    }
    let parsed = (
        serde_json::from_slice::<Value>(golden_body),
        serde_json::from_slice::<Value>(actual_body),
    );
    if let (Ok(mut want), Ok(mut got)) = parsed {
        selection.mask(&mut want);
        selection.mask(&mut got);
        if let Some(difference) = json_difference(&want, &got) {
            out.push(format!("body {difference}"));
        }
    } else if golden_body != actual_body {
        out.push(format!(
            "body: golden {:?} != actual {:?}",
            shorten(&String::from_utf8_lossy(golden_body)),
            shorten(&String::from_utf8_lossy(actual_body))
        ));
    }
    out
}
```

`native/crates/omlx-conform/src/lib.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Conformance tools: golden replayer, semantic stream comparator and the EWP suite.

pub mod compare;
pub mod golden;
pub mod masks;
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-conform`
Expected: `masks` `test result: ok. 5 passed`, `compare` 6 passed, `golden` 4 passed.

- [ ] **Step 6: Lint**

Run: `cd native && cargo fmt -p omlx-conform --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-conform --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warning.

- [ ] **Step 7: Commit**

```bash
git add native/crates/omlx-conform/Cargo.toml \
  native/crates/omlx-conform/src/lib.rs \
  native/crates/omlx-conform/src/golden.rs \
  native/crates/omlx-conform/src/masks.rs \
  native/crates/omlx-conform/src/compare.rs \
  native/crates/omlx-conform/tests/masks.rs \
  native/crates/omlx-conform/tests/compare.rs \
  native/crates/omlx-conform/tests/golden.rs
git commit -F - <<'EOF'
feat: add golden exchanges, volatile masks and the stream comparator

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 5: Replayer, EWP conformance suite and the `omlx-conform` CLI

**Model:** opus
**Chain:** contracts
**Depends on:** 4

**Files:**
- Modify: `native/crates/omlx-conform/Cargo.toml` (add one dependency line)
- Create: `native/crates/omlx-conform/src/replay.rs`, `native/crates/omlx-conform/src/ewp_suite.rs`
- Modify: `native/crates/omlx-conform/src/lib.rs`, `native/crates/omlx-conform/src/main.rs` (replace both files)
- Test: `native/crates/omlx-conform/tests/replay.rs`, `native/crates/omlx-conform/tests/ewp_suite.rs`, `native/crates/omlx-conform/tests/cli.rs`

**Interfaces:**
- Consumes: Task 2 `omlx_ewp::client::{exchange, EwpClient, EwpError}`, `omlx_ewp::server::bind`; Task 3 `omlx_ewp::fake::{FakeHost, Fault, FAKE_LLM, FAKE_EMBED, FAKE_RERANK}`; Task 1 wire types and `omlx_ewp::SCHEMA_JSON`; Task 4 `golden::{Exchange, Payload, RecordedRequest, RecordedResponse, load}`, `masks::Masks`, `compare::compare`.
- Produces:
  - `omlx_conform::replay`: `Target::new(base_url: &str, uds: Option<PathBuf>) -> anyhow::Result<Target>` (`http://` only; the URL's authority becomes the `Host` header and, without `uds`, the TCP address); `send(&Target, &RecordedRequest) -> anyhow::Result<RecordedResponse>` (recorded headers are sent as recorded except `host`); `Outcome { test, seq, method, target, differences: Vec<String>, response: RecordedResponse }` (serde `Serialize`) with `lines(&self) -> Vec<String>` (`DIFF <test> #<seq> <method> <target>: <difference>`); `replay(&Target, &Masks, &[Exchange], timeout: Duration) -> anyhow::Result<Vec<Outcome>>` (in order; the path for mask selection is the target without its query).
  - `omlx_conform::ewp_suite`: `SuiteOptions { model, embedding_model: Option<String>, rerank_model: Option<String> }`, `Verdict::{Pass, Skip(String), Fail(String)}`, `CheckResult { name: &'static str, verdict }` with `line()` (`ok <name>`, `skip <name>: <reason>`, `FAIL <name>: <detail>`), `run(&EwpClient, &SuiteOptions) -> Vec<CheckResult>` running, in this order, `hello, memory_shape, generation_greedy, generation_deterministic, completion_input, unknown_model, invalid_request, duplicate_id, delete_aborts, drop_aborts, prepare, evict, embeddings, rerank`, and `summary(&[CheckResult]) -> String` (`ewp conformance: <p> passed, <s> skipped, <f> failed`).
  - Binary `omlx-conform` (Tasks 7 to 10 call it by these exact flags):
    - `omlx-conform replay --base-url <http://host[:port]> [--uds <socket>] --goldens <file.jsonl|dir> --masks <masks.json> [--emit <out.jsonl>] [--timeout-seconds 60]`: prints the `DIFF` lines, then `replay: <n> exchanges, <d> with differences`; `--emit` writes one serialized `Outcome` per line (the received answer is in its `response` member). Exit 0 without differences, 1 with differences, 2 on an error (message on stderr prefixed `omlx-conform: `).
    - `omlx-conform ewp --uds <socket> --model <id> [--embedding-model <id>] [--rerank-model <id>]`: one result line per check, then the summary; exit 0 when nothing failed, 1 otherwise. Checks without their optional model are skipped.
    - `omlx-conform ewp-fake --uds <socket>`: binds, prints `listening <socket>` and serves `FakeHost` until SIGTERM or SIGINT, then removes the socket file and exits 0.

The suite checks every generation stream against the schema and the ordering rules of the spec (first `queued` carrying the request id and model, at most one `loading` and only before the first `out`, a terminal `out`, non-decreasing `completion_tokens`); greedy output (`temperature: 0`) of two identical requests must be identical; `DELETE` twice must end a 1024-token generation with `finish_reason: "abort"`; dropping a stream must bring the model row back to `active == 0 && leases == 0` within 10 s and the id must be reusable; `prepare`'s `prompt_tokens` must equal the generation's; after `evict` the next generation must report exactly one `loading`; unknown models are 404 for `prepare` and `evict` and end a generation with `queued` then `error` `model_not_found`. Generation ids are `conf-<pid>-<check>`.

- [ ] **Step 1: Write the failing tests**

`native/crates/omlx-conform/tests/replay.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Replaying goldens against a live server over a Unix socket and over TCP.

use std::time::Duration;

use axum::Router;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use omlx_conform::golden::{self, Exchange};
use omlx_conform::masks::Masks;
use omlx_conform::replay::{Target, replay};
use tempfile::TempDir;

const MASKS: &str = r#"{"version": 1, "ignore_response_headers": ["date", "content-length"],
  "mask_response_headers": [], "rules": [{"path": "/echo", "json": ["/id"]}]}"#;

fn app() -> Router {
    Router::new()
        .route("/health", get(|| async { r#"{"status":"ok"}"# }))
        .route(
            "/echo",
            post(|headers: HeaderMap, body: String| async move {
                let host = headers["host"].to_str().unwrap_or_default().to_owned();
                format!(r#"{{"id":"{}","host":"{host}","body":{body}}}"#, body.len())
            }),
        )
}

fn line(
    test: &str,
    seq: u32,
    method: &str,
    target: &str,
    body: &str,
    status: u16,
    answer: &str,
) -> String {
    serde_json::json!({
        "test": test, "seq": seq,
        "request": {"method": method, "target": target,
                    "headers": [["host", "recorded"], ["content-type", "application/json"]], "body": body},
        "response": {"status": status, "headers": [["content-type", "text/plain; charset=utf-8"]], "body": answer}
    })
    .to_string()
}

fn goldens(answer_id: &str) -> Vec<Exchange> {
    let text = [
        line("t::a", 0, "GET", "/health", "", 200, r#"{"status":"ok"}"#),
        line(
            "t::a",
            1,
            "POST",
            "/echo?x=1",
            r#"{"k":1}"#,
            200,
            &format!(r#"{{"id":"{answer_id}","host":"testserver","body":{{"k":1}}}}"#),
        ),
    ]
    .join("\n");
    golden::parse_jsonl(&text, "inline").unwrap()
}

async fn serve_uds() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.sock");
    let listener = omlx_ewp::server::bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, app()).await });
    (dir, path)
}

#[tokio::test]
async fn a_conformant_server_has_no_differences() {
    let (_dir, path) = serve_uds().await;
    let target = Target::new("http://testserver", Some(path)).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let outcomes = replay(&target, &masks, &goldens("99"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.differences.is_empty()),
        "{outcomes:?}"
    );
    assert_eq!(
        outcomes[1].response.payload.body.as_deref(),
        Some(r#"{"id":"7","host":"testserver","body":{"k":1}}"#)
    );
}

#[tokio::test]
async fn differences_become_diff_lines() {
    let (_dir, path) = serve_uds().await;
    let target = Target::new("http://testserver", Some(path)).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let mut exchanges = goldens("7");
    exchanges[0].response.payload.body = Some(r#"{"status":"down"}"#.to_owned());
    let outcomes = replay(&target, &masks, &exchanges, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        outcomes[0].lines(),
        [r#"DIFF t::a #0 GET /health: body /status: golden "down" != actual "ok""#]
    );
    assert_eq!(outcomes[1].lines(), Vec::<String>::new());
}

#[tokio::test]
async fn tcp_targets_use_the_base_url_address() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app()).await });
    let target = Target::new(&format!("http://127.0.0.1:{port}"), None).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let outcomes = replay(&target, &masks, &goldens("7"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        outcomes[1].lines(),
        [format!(
            r#"DIFF t::a #1 POST /echo?x=1: body /host: golden "testserver" != actual "127.0.0.1:{port}""#
        )]
    );
}

#[tokio::test]
async fn unreachable_targets_and_bad_urls_are_errors() {
    assert_eq!(
        Target::new("https://x", None).unwrap_err().to_string(),
        "--base-url must be an http:// URL"
    );
    let dir = tempfile::tempdir().unwrap();
    let target = Target::new("http://testserver", Some(dir.path().join("none.sock"))).unwrap();
    let masks = Masks::parse(MASKS).unwrap();
    let error = replay(&target, &masks, &goldens("7"), Duration::from_secs(5))
        .await
        .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.starts_with("t::a #0: connect "), "{message}");
    assert!(message.contains("none.sock"), "{message}");
}
```

`native/crates/omlx-conform/tests/ewp_suite.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The EWP suite passes on the fake host and catches a host that breaks the protocol.

use omlx_conform::ewp_suite::{self, SuiteOptions, Verdict};
use omlx_ewp::client::EwpClient;
use omlx_ewp::fake::{FAKE_EMBED, FAKE_LLM, FAKE_RERANK, FakeHost, Fault};
use tempfile::TempDir;

fn serve(host: FakeHost) -> (TempDir, EwpClient) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ewp.sock");
    let listener = omlx_ewp::server::bind(&path).unwrap();
    tokio::spawn(async move { axum::serve(listener, host.router()).await });
    (dir, EwpClient::new(path))
}

fn options(embedding: bool) -> SuiteOptions {
    SuiteOptions {
        model: FAKE_LLM.to_owned(),
        embedding_model: embedding.then(|| FAKE_EMBED.to_owned()),
        rerank_model: embedding.then(|| FAKE_RERANK.to_owned()),
    }
}

#[tokio::test]
async fn every_check_passes_on_the_fake_host() {
    let (_dir, client) = serve(FakeHost::new());
    let results = ewp_suite::run(&client, &options(true)).await;
    let lines: Vec<String> = results.iter().map(|result| result.line()).collect();
    assert_eq!(
        lines,
        [
            "ok hello",
            "ok memory_shape",
            "ok generation_greedy",
            "ok generation_deterministic",
            "ok completion_input",
            "ok unknown_model",
            "ok invalid_request",
            "ok duplicate_id",
            "ok delete_aborts",
            "ok drop_aborts",
            "ok prepare",
            "ok evict",
            "ok embeddings",
            "ok rerank",
        ]
    );
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 14 passed, 0 skipped, 0 failed"
    );
}

#[tokio::test]
async fn optional_models_are_skipped() {
    let (_dir, client) = serve(FakeHost::new());
    let results = ewp_suite::run(&client, &options(false)).await;
    assert_eq!(
        results[12].verdict,
        Verdict::Skip("no --embedding-model".to_owned())
    );
    assert_eq!(results[13].line(), "skip rerank: no --rerank-model");
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 12 passed, 2 skipped, 0 failed"
    );
}

#[tokio::test]
async fn a_host_that_drops_the_terminal_event_fails() {
    let (_dir, client) = serve(FakeHost::with_fault(Fault::NoTerminal));
    let results = ewp_suite::run(&client, &options(false)).await;
    let failed: Vec<String> = results
        .iter()
        .filter(|result| matches!(result.verdict, Verdict::Fail(_)))
        .map(|result| result.line())
        .collect();
    assert_eq!(
        failed,
        [
            "FAIL generation_greedy: the stream ended without a terminal event",
            "FAIL generation_deterministic: the stream ended without a terminal event",
            "FAIL completion_input: the stream ended without a terminal event",
            "FAIL drop_aborts: the stream ended without a terminal event",
            "FAIL prepare: the stream ended without a terminal event",
            "FAIL evict: the stream ended without a terminal event",
        ]
    );
}

#[tokio::test]
async fn an_absent_host_fails_every_check_that_needs_it() {
    let dir = tempfile::tempdir().unwrap();
    let client = EwpClient::new(dir.path().join("none.sock"));
    let results = ewp_suite::run(&client, &options(false)).await;
    assert_eq!(
        ewp_suite::summary(&results),
        "ewp conformance: 0 passed, 2 skipped, 12 failed"
    );
    assert!(results[0].line().starts_with("FAIL hello: connect "));
}
```

`native/crates/omlx-conform/tests/cli.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The `omlx-conform` binary: `ewp-fake`, `ewp` and `replay` with their exit codes.

use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_omlx-conform");

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn stdout(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_suite_passes_against_ewp_fake_and_sigterm_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("fake.sock");
    let socket_arg = socket.to_str().unwrap();
    let mut fake = Command::new(BIN)
        .args(["ewp-fake", "--uds", socket_arg])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(fake.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert_eq!(first, format!("listening {socket_arg}\n"));

    let output = run(&[
        "ewp",
        "--uds",
        socket_arg,
        "--model",
        "fake-llm",
        "--embedding-model",
        "fake-embed",
        "--rerank-model",
        "fake-rerank",
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output).last().map(String::as_str),
        Some("ewp conformance: 14 passed, 0 skipped, 0 failed")
    );

    let wrong_model = run(&["ewp", "--uds", socket_arg, "--model", "nope"]);
    assert_eq!(wrong_model.status.code(), Some(1));
    assert!(stdout(&wrong_model).contains(&"ok hello".to_owned()));

    let killed = Command::new("kill")
        .args(["-TERM", &fake.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    assert_eq!(fake.wait().unwrap().code(), Some(0));
    assert!(!socket.exists());
}

#[test]
fn replay_exit_codes_tell_differences_from_errors() {
    let dir = tempfile::tempdir().unwrap();
    let masks = dir.path().join("masks.json");
    std::fs::write(
        &masks,
        r#"{"version":1,"ignore_response_headers":[],"mask_response_headers":[],"rules":[]}"#,
    )
    .unwrap();
    let goldens = dir.path().join("none.jsonl");
    std::fs::write(&goldens, "").unwrap();
    let empty = run(&[
        "replay",
        "--base-url",
        "http://testserver",
        "--goldens",
        goldens.to_str().unwrap(),
        "--masks",
        masks.to_str().unwrap(),
    ]);
    assert_eq!(empty.status.code(), Some(0));
    assert_eq!(stdout(&empty), ["replay: 0 exchanges, 0 with differences"]);

    std::fs::write(&masks, r#"{"version":2}"#).unwrap();
    let broken = run(&[
        "replay",
        "--base-url",
        "http://testserver",
        "--goldens",
        goldens.to_str().unwrap(),
        "--masks",
        masks.to_str().unwrap(),
    ]);
    assert_eq!(broken.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&broken.stderr).starts_with("omlx-conform: masks file"),
        "{broken:?}"
    );
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-conform --test replay --test ewp_suite --test cli`
Expected: FAIL to compile with `error[E0432]: unresolved import` for `omlx_conform::replay` and `omlx_conform::ewp_suite` (and `axum` in `tests/replay.rs`).

- [ ] **Step 3: Add the dependency**

In `native/crates/omlx-conform/Cargo.toml`, under `[dependencies]`, add the line `axum.workspace = true` directly after `anyhow.workspace = true` (so the block reads `anyhow`, `axum`, `base64`, `bytes`, ...).

- [ ] **Step 4: Implement the replayer, the suite and the CLI**

`native/crates/omlx-conform/src/replay.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Send recorded requests to a server and compare its answers with the goldens.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use http::{Request, Uri, header};
use http_body_util::{BodyExt, Full};
use omlx_ewp::client::exchange;
use serde::Serialize;
use tokio::net::{TcpStream, UnixStream};

use crate::compare::compare;
use crate::golden::{Exchange, Payload, RecordedRequest, RecordedResponse};
use crate::masks::Masks;

/// Where requests are sent.
#[derive(Debug, Clone)]
pub struct Target {
    authority: String,
    address: String,
    uds: Option<PathBuf>,
}

impl Target {
    /// A target for `base_url` (`http://host[:port]`), reached over `uds` when given.
    pub fn new(base_url: &str, uds: Option<PathBuf>) -> Result<Self> {
        let uri: Uri = base_url.parse().context("--base-url")?;
        if uri.scheme_str() != Some("http") {
            bail!("--base-url must be an http:// URL");
        }
        let Some(authority) = uri.authority() else {
            bail!("--base-url has no host");
        };
        Ok(Self {
            authority: authority.to_string(),
            address: format!(
                "{}:{}",
                authority.host(),
                authority.port_u16().unwrap_or(80)
            ),
            uds,
        })
    }
}

fn build(target: &Target, recorded: &RecordedRequest) -> Result<Request<Full<Bytes>>> {
    let mut builder = Request::builder()
        .method(recorded.method.as_str())
        .uri(recorded.target.as_str())
        .header(header::HOST, &target.authority);
    for (name, value) in &recorded.headers {
        if !name.eq_ignore_ascii_case("host") {
            builder = builder.header(name, value);
        }
    }
    let body = recorded.payload.to_bytes()?;
    builder
        .body(Full::new(Bytes::from(body)))
        .context("recorded request")
}

/// Send one recorded request and read the whole answer.
pub async fn send(target: &Target, recorded: &RecordedRequest) -> Result<RecordedResponse> {
    let request = build(target, recorded)?;
    let (response, _connection) = match &target.uds {
        Some(path) => {
            let stream = UnixStream::connect(path)
                .await
                .with_context(|| format!("connect {}", path.display()))?;
            exchange(stream, request).await?
        }
        None => {
            let stream = TcpStream::connect(&target.address)
                .await
                .with_context(|| format!("connect {}", target.address))?;
            exchange(stream, request).await?
        }
    };
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = response.into_body().collect().await?.to_bytes();
    Ok(RecordedResponse {
        status,
        headers,
        payload: Payload::from_bytes(&body),
        complete: true,
    })
}

/// The result of replaying one exchange.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub test: String,
    pub seq: u32,
    pub method: String,
    pub target: String,
    pub differences: Vec<String>,
    pub response: RecordedResponse,
}

impl Outcome {
    /// One `DIFF` line per difference.
    pub fn lines(&self) -> Vec<String> {
        self.differences
            .iter()
            .map(|difference| {
                format!(
                    "DIFF {} #{} {} {}: {difference}",
                    self.test, self.seq, self.method, self.target
                )
            })
            .collect()
    }
}

/// Replay `exchanges` in order; each request may take at most `timeout`.
pub async fn replay(
    target: &Target,
    masks: &Masks,
    exchanges: &[Exchange],
    timeout: Duration,
) -> Result<Vec<Outcome>> {
    let mut outcomes = Vec::with_capacity(exchanges.len());
    for golden in exchanges {
        let label = format!("{} #{}", golden.test, golden.seq);
        let actual = tokio::time::timeout(timeout, send(target, &golden.request))
            .await
            .with_context(|| format!("{label}: no answer within {timeout:?}"))?
            .with_context(|| label.clone())?;
        let path = golden
            .request
            .target
            .split_once('?')
            .map_or(golden.request.target.as_str(), |(path, _)| path);
        let differences = compare(
            masks,
            path,
            &golden.response,
            &golden.response.payload.to_bytes()?,
            &actual,
            &actual.payload.to_bytes()?,
        );
        outcomes.push(Outcome {
            test: golden.test.clone(),
            seq: golden.seq,
            method: golden.request.method.clone(),
            target: golden.request.target.clone(),
            differences,
            response: actual,
        });
    }
    Ok(outcomes)
}
```

`native/crates/omlx-conform/src/ewp_suite.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The EWP v1 conformance suite: every host has to pass it.

use std::future::Future;
use std::time::Duration;

use http::{Method, StatusCode};
use omlx_ewp::SCHEMA_JSON;
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::types::{
    EmbeddingsRequest, ErrorBody, Event, EvictRequest, GenerationRequest, Input, ModelRow, Out,
    PrepareRequest, RerankRequest, Sampling,
};
use serde_json::{Value, json};

const LONG: u32 = 1024;
const POLL: Duration = Duration::from_millis(20);
const SETTLE: Duration = Duration::from_secs(10);
const UNKNOWN_MODEL: &str = "ewp-conformance-no-such-model";

/// What the suite runs against.
#[derive(Debug, Clone)]
pub struct SuiteOptions {
    pub model: String,
    pub embedding_model: Option<String>,
    pub rerank_model: Option<String>,
}

/// How one check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Skip(String),
    Fail(String),
}

/// One check with its verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: &'static str,
    pub verdict: Verdict,
}

impl CheckResult {
    /// The report line: `ok name`, `skip name: reason` or `FAIL name: detail`.
    pub fn line(&self) -> String {
        match &self.verdict {
            Verdict::Pass => format!("ok {}", self.name),
            Verdict::Skip(reason) => format!("skip {}: {reason}", self.name),
            Verdict::Fail(detail) => format!("FAIL {}: {detail}", self.name),
        }
    }
}

type Check = Result<Verdict, String>;

fn text(error: EwpError) -> String {
    error.to_string()
}

fn ensure(condition: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message()) }
}

fn validate(definition: &str, instance: &Value) -> Result<(), String> {
    let mut schema: Value = serde_json::from_str(SCHEMA_JSON).map_err(|e| e.to_string())?;
    schema["$ref"] = json!(format!("#/$defs/{definition}"));
    let validator = jsonschema::validator_for(&schema).map_err(|e| e.to_string())?;
    let errors: Vec<String> = validator
        .iter_errors(instance)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect();
    ensure(errors.is_empty(), || {
        format!("{definition} schema: {}", errors.join("; "))
    })
}

struct Suite<'a> {
    client: &'a EwpClient,
    options: &'a SuiteOptions,
    run: u32,
}

/// The events of a finished generation, checked against the ordering rules.
struct Finished {
    loading: usize,
    text: String,
    last: Out,
}

impl Suite<'_> {
    fn request(&self, name: &str, model: &str, max_tokens: u32) -> GenerationRequest {
        GenerationRequest {
            id: format!("conf-{}-{name}", self.run),
            model: model.to_owned(),
            input: Input::Chat {
                messages: vec![json!({"role": "user", "content": "hello world"})],
                tools: None,
                chat_template_kwargs: None,
            },
            sampling: Sampling {
                max_tokens: Some(max_tokens),
                temperature: Some(0.0),
                ..Sampling::default()
            },
        }
    }

    async fn events(&self, request: &GenerationRequest) -> Result<Vec<Event>, String> {
        let mut stream = self.client.generate(request).await.map_err(text)?;
        let mut events = Vec::new();
        while let Some(event) = stream.next().await.map_err(text)? {
            events.push(event);
        }
        Ok(events)
    }

    async fn finished(&self, request: &GenerationRequest) -> Result<Finished, String> {
        let events = self.events(request).await?;
        let names: Vec<&str> = events.iter().map(Event::name).collect();
        for event in &events {
            let data: Value = serde_json::from_str(&event.data().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let definition = match event {
                Event::Queued(_) => "Queued",
                Event::Loading(_) => "Loading",
                Event::Out(_) => "Out",
                Event::Error(_) => "ErrorInfo",
            };
            validate(definition, &data)?;
        }
        match events.first() {
            Some(Event::Queued(queued)) => ensure(
                queued.id == request.id && queued.model == request.model,
                || format!("queued carries {queued:?}"),
            )?,
            _ => return Err(format!("first event is not queued: {names:?}")),
        }
        let loading = names.iter().filter(|name| **name == "loading").count();
        let first_out = names.iter().position(|name| *name == "out");
        let last_loading = names.iter().rposition(|name| *name == "loading");
        ensure(loading <= 1, || format!("{loading} loading events"))?;
        ensure(
            names.iter().filter(|name| **name == "queued").count() == 1,
            || format!("queued repeated: {names:?}"),
        )?;
        if let (Some(out), Some(loading)) = (first_out, last_loading) {
            ensure(loading < out, || format!("loading after out: {names:?}"))?;
        }
        let outs: Vec<&Out> = events
            .iter()
            .filter_map(|event| match event {
                Event::Out(out) => Some(out),
                _ => None,
            })
            .collect();
        let Some(Event::Out(last)) = events.last() else {
            return Err(format!("the stream does not end with out: {names:?}"));
        };
        ensure(
            outs.windows(2)
                .all(|pair| pair[0].completion_tokens <= pair[1].completion_tokens),
            || "completion_tokens decreased".to_owned(),
        )?;
        Ok(Finished {
            loading,
            text: outs.iter().map(|out| out.new_text.as_str()).collect(),
            last: last.clone(),
        })
    }

    async fn row(&self, model: &str) -> Result<ModelRow, String> {
        let memory = self.client.memory().await.map_err(text)?;
        memory
            .models
            .into_iter()
            .find(|row| row.id == model)
            .ok_or_else(|| format!("memory has no row for '{model}'"))
    }

    /// Poll `/memory` until `settled` holds; EWP has no event for it.
    async fn settle(&self, what: &str, settled: impl Fn(&ModelRow) -> bool) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + SETTLE;
        loop {
            let row = self.row(&self.options.model).await?;
            if settled(&row) {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!("{what} not reached within {SETTLE:?}: {row:?}"));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn hello(&self) -> Check {
        let (status, body) = self
            .client
            .raw(Method::GET, "/hello", None)
            .await
            .map_err(text)?;
        ensure(status == StatusCode::OK, || format!("status {status}"))?;
        let hello: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("Hello", &hello)?;
        let capabilities = hello["capabilities"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        ensure(capabilities.contains(&json!("generations")), || {
            "capabilities lack 'generations'".to_owned()
        })?;
        Ok(Verdict::Pass)
    }

    async fn memory_shape(&self) -> Check {
        let (status, body) = self
            .client
            .raw(Method::GET, "/memory", None)
            .await
            .map_err(text)?;
        ensure(status == StatusCode::OK, || format!("status {status}"))?;
        let memory: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("Memory", &memory)?;
        self.row(&self.options.model).await?;
        Ok(Verdict::Pass)
    }

    async fn generation_greedy(&self) -> Check {
        let request = self.request("greedy", &self.options.model, 8);
        let finished = self.finished(&request).await?;
        let last = &finished.last;
        ensure(
            matches!(last.finish_reason.as_deref(), Some("length" | "stop")),
            || format!("finish_reason {:?}", last.finish_reason),
        )?;
        ensure((1..=8).contains(&last.completion_tokens), || {
            format!("completion_tokens {}", last.completion_tokens)
        })?;
        ensure(last.prompt_tokens >= 1, || "prompt_tokens is 0".to_owned())?;
        ensure(!finished.text.is_empty(), || "no text".to_owned())?;
        Ok(Verdict::Pass)
    }

    async fn generation_deterministic(&self) -> Check {
        let first = self
            .finished(&self.request("det-a", &self.options.model, 8))
            .await?;
        let second = self
            .finished(&self.request("det-b", &self.options.model, 8))
            .await?;
        ensure(first.text == second.text, || {
            format!("texts differ: {:?} vs {:?}", first.text, second.text)
        })?;
        ensure(
            first.last.completion_tokens == second.last.completion_tokens
                && first.last.finish_reason == second.last.finish_reason,
            || "usage or finish reason differ".to_owned(),
        )?;
        Ok(Verdict::Pass)
    }

    async fn completion_input(&self) -> Check {
        let mut request = self.request("completion", &self.options.model, 4);
        request.input = Input::Completion {
            prompt: "hello world".to_owned(),
        };
        let finished = self.finished(&request).await?;
        ensure((1..=4).contains(&finished.last.completion_tokens), || {
            format!("completion_tokens {}", finished.last.completion_tokens)
        })?;
        Ok(Verdict::Pass)
    }

    async fn unknown_model(&self) -> Check {
        let events = self
            .events(&self.request("unknown", UNKNOWN_MODEL, 4))
            .await?;
        let names: Vec<&str> = events.iter().map(Event::name).collect();
        ensure(names == ["queued", "error"], || format!("events {names:?}"))?;
        match &events[1] {
            Event::Error(error) if error.code == "model_not_found" => Ok(Verdict::Pass),
            other => Err(format!("terminal {other:?}")),
        }
    }

    async fn refusal(&self, body: Vec<u8>) -> Result<(), String> {
        let (status, body) = self
            .client
            .raw(Method::POST, "/generations", Some(body))
            .await
            .map_err(text)?;
        ensure(status == StatusCode::BAD_REQUEST, || {
            format!("status {status}")
        })?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("ErrorBody", &value)?;
        let parsed: ErrorBody = serde_json::from_value(value).map_err(|e| e.to_string())?;
        ensure(parsed.error.code == "invalid_request", || {
            format!("code {}", parsed.error.code)
        })
    }

    async fn invalid_request(&self) -> Check {
        self.refusal(b"{not json".to_vec()).await?;
        let mut spaced = self.request("x", &self.options.model, 1);
        spaced.id = "has space".to_owned();
        self.refusal(serde_json::to_vec(&spaced).map_err(|e| e.to_string())?)
            .await?;
        let mut empty = serde_json::to_value(self.request("empty", &self.options.model, 1))
            .map_err(|e| e.to_string())?;
        empty["input"]["messages"] = json!([]);
        self.refusal(empty.to_string().into_bytes()).await?;
        Ok(Verdict::Pass)
    }

    async fn duplicate_id(&self) -> Check {
        let request = self.request("dup", &self.options.model, LONG);
        let mut live = self.client.generate(&request).await.map_err(text)?;
        let first = live.next().await.map_err(text)?;
        ensure(matches!(first, Some(Event::Queued(_))), || {
            format!("first event {first:?}")
        })?;
        let verdict = match self.client.generate(&request).await {
            Err(EwpError::Status {
                status: 409, code, ..
            }) if code == "duplicate_generation" => Ok(Verdict::Pass),
            Err(other) => Err(other.to_string()),
            Ok(_) => Err("a second generation with a live id was accepted".to_owned()),
        };
        self.client
            .delete_generation(&request.id)
            .await
            .map_err(text)?;
        while live.next().await.map_err(text)?.is_some() {}
        verdict
    }

    async fn delete_aborts(&self) -> Check {
        self.client
            .delete_generation("conf-never-started")
            .await
            .map_err(text)?;
        let request = self.request("delete", &self.options.model, LONG);
        let mut stream = self.client.generate(&request).await.map_err(text)?;
        let mut deleted = false;
        let mut terminal = None;
        while let Some(event) = stream.next().await.map_err(text)? {
            match event {
                Event::Out(out) if out.finished => terminal = Some(out),
                Event::Out(_) if !deleted => {
                    deleted = true;
                    for _ in 0..2 {
                        self.client
                            .delete_generation(&request.id)
                            .await
                            .map_err(text)?;
                    }
                }
                Event::Error(error) => return Err(format!("error event {error:?}")),
                _ => {}
            }
        }
        let terminal = terminal.ok_or("no terminal out")?;
        ensure(terminal.finish_reason.as_deref() == Some("abort"), || {
            format!("finish_reason {:?}", terminal.finish_reason)
        })?;
        ensure(terminal.completion_tokens < u64::from(LONG), || {
            "the generation ran to its end".to_owned()
        })?;
        self.settle("idle after delete", |row| {
            row.active == 0 && row.leases == 0
        })
        .await?;
        Ok(Verdict::Pass)
    }

    async fn drop_aborts(&self) -> Check {
        let request = self.request("drop", &self.options.model, LONG);
        let mut stream = self.client.generate(&request).await.map_err(text)?;
        loop {
            match stream.next().await.map_err(text)? {
                Some(Event::Out(out)) if !out.finished => break,
                Some(Event::Queued(_) | Event::Loading(_)) => {}
                other => return Err(format!("no output before the end: {other:?}")),
            }
        }
        drop(stream);
        self.settle("idle after drop", |row| row.active == 0 && row.leases == 0)
            .await?;
        let again = self
            .finished(&self.request("drop", &self.options.model, 2))
            .await?;
        ensure(again.last.completion_tokens >= 1, || {
            "the id of a dropped generation cannot be reused".to_owned()
        })?;
        Ok(Verdict::Pass)
    }

    async fn prepare(&self) -> Check {
        let request = self.request("prepare", &self.options.model, 1);
        let prepared = match self
            .client
            .prepare(&PrepareRequest {
                model: request.model.clone(),
                input: request.input.clone(),
            })
            .await
        {
            Ok(prepared) => prepared,
            Err(EwpError::Status { status: 501, .. }) => {
                return Ok(Verdict::Skip("the host answers 501".to_owned()));
            }
            Err(other) => return Err(other.to_string()),
        };
        ensure(!prepared.prompt.is_empty(), || "empty prompt".to_owned())?;
        ensure(
            prepared.prompt_tokens == prepared.token_ids.len() as u64,
            || "prompt_tokens differs from the number of token_ids".to_owned(),
        )?;
        let finished = self.finished(&request).await?;
        ensure(
            finished.last.prompt_tokens == prepared.prompt_tokens,
            || {
                format!(
                    "prepare counts {} prompt tokens, the generation {}",
                    prepared.prompt_tokens, finished.last.prompt_tokens
                )
            },
        )?;
        let missing = self
            .client
            .prepare(&PrepareRequest {
                model: UNKNOWN_MODEL.to_owned(),
                input: request.input,
            })
            .await;
        ensure(
            matches!(missing, Err(EwpError::Status { status: 404, .. })),
            || format!("unknown model: {missing:?}"),
        )?;
        Ok(Verdict::Pass)
    }

    async fn evict(&self) -> Check {
        let model = &self.options.model;
        self.finished(&self.request("evict-a", model, 1)).await?;
        self.settle("idle before evict", |row| {
            row.loaded && row.active == 0 && row.leases == 0
        })
        .await?;
        let answer = self
            .client
            .evict(model, &EvictRequest::default())
            .await
            .map_err(text)?;
        ensure(&answer.id == model, || format!("answer {answer:?}"))?;
        self.settle("unloaded after evict", |row| !row.loaded && !row.loading)
            .await?;
        let reloaded = self.finished(&self.request("evict-b", model, 1)).await?;
        ensure(reloaded.loading == 1, || {
            format!("{} loading events after an evict", reloaded.loading)
        })?;
        let missing = self
            .client
            .evict(UNKNOWN_MODEL, &EvictRequest::default())
            .await;
        ensure(
            matches!(missing, Err(EwpError::Status { status: 404, .. })),
            || format!("unknown model: {missing:?}"),
        )?;
        Ok(Verdict::Pass)
    }

    async fn embeddings(&self) -> Check {
        let Some(model) = &self.options.embedding_model else {
            return Ok(Verdict::Skip("no --embedding-model".to_owned()));
        };
        let answer = self
            .client
            .embeddings(&EmbeddingsRequest {
                model: model.clone(),
                input: vec!["hello world".to_owned(), "zulu".to_owned()],
            })
            .await
            .map_err(text)?;
        ensure(answer.embeddings.len() == 2, || {
            format!("{} vectors for 2 inputs", answer.embeddings.len())
        })?;
        ensure(
            answer.dimensions >= 1
                && answer
                    .embeddings
                    .iter()
                    .all(|vector| vector.len() == answer.dimensions as usize),
            || "vector lengths differ from dimensions".to_owned(),
        )?;
        Ok(Verdict::Pass)
    }

    async fn rerank(&self) -> Check {
        let Some(model) = &self.options.rerank_model else {
            return Ok(Verdict::Skip("no --rerank-model".to_owned()));
        };
        let answer = self
            .client
            .rerank(&RerankRequest {
                model: model.clone(),
                query: "hello".to_owned(),
                documents: vec![
                    "hello world".to_owned(),
                    "zulu".to_owned(),
                    "one two".to_owned(),
                ],
                top_n: Some(2),
            })
            .await
            .map_err(text)?;
        ensure(answer.scores.len() == 3, || {
            format!("{} scores for 3 documents", answer.scores.len())
        })?;
        ensure(
            answer.indices.len() == 2 && answer.indices.iter().all(|index| *index < 3),
            || format!("indices {:?}", answer.indices),
        )?;
        Ok(Verdict::Pass)
    }
}

async fn record(
    results: &mut Vec<CheckResult>,
    name: &'static str,
    check: impl Future<Output = Check>,
) {
    let verdict = check.await.unwrap_or_else(Verdict::Fail);
    results.push(CheckResult { name, verdict });
}

/// Run every check against the host behind `client`, in a fixed order.
pub async fn run(client: &EwpClient, options: &SuiteOptions) -> Vec<CheckResult> {
    let suite = Suite {
        client,
        options,
        run: std::process::id(),
    };
    let mut results = Vec::new();
    record(&mut results, "hello", suite.hello()).await;
    record(&mut results, "memory_shape", suite.memory_shape()).await;
    record(&mut results, "generation_greedy", suite.generation_greedy()).await;
    record(
        &mut results,
        "generation_deterministic",
        suite.generation_deterministic(),
    )
    .await;
    record(&mut results, "completion_input", suite.completion_input()).await;
    record(&mut results, "unknown_model", suite.unknown_model()).await;
    record(&mut results, "invalid_request", suite.invalid_request()).await;
    record(&mut results, "duplicate_id", suite.duplicate_id()).await;
    record(&mut results, "delete_aborts", suite.delete_aborts()).await;
    record(&mut results, "drop_aborts", suite.drop_aborts()).await;
    record(&mut results, "prepare", suite.prepare()).await;
    record(&mut results, "evict", suite.evict()).await;
    record(&mut results, "embeddings", suite.embeddings()).await;
    record(&mut results, "rerank", suite.rerank()).await;
    results
}

/// The last line of a report.
pub fn summary(results: &[CheckResult]) -> String {
    let count =
        |wanted: fn(&Verdict) -> bool| results.iter().filter(|r| wanted(&r.verdict)).count();
    format!(
        "ewp conformance: {} passed, {} skipped, {} failed",
        count(|verdict| matches!(verdict, Verdict::Pass)),
        count(|verdict| matches!(verdict, Verdict::Skip(_))),
        count(|verdict| matches!(verdict, Verdict::Fail(_))),
    )
}
```

`native/crates/omlx-conform/src/lib.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Conformance tools: golden replayer, semantic stream comparator and the EWP suite.

pub mod compare;
pub mod ewp_suite;
pub mod golden;
pub mod masks;
pub mod replay;
```

`native/crates/omlx-conform/src/main.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `omlx-conform`: replay HTTP goldens, run the EWP suite, serve the fake EWP host.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use omlx_conform::ewp_suite::{self, SuiteOptions, Verdict};
use omlx_conform::golden;
use omlx_conform::masks::Masks;
use omlx_conform::replay::{Target, replay};
use omlx_ewp::client::EwpClient;
use omlx_ewp::fake::FakeHost;
use tokio::signal::unix::{SignalKind, signal};

#[derive(Debug, Parser)]
#[command(name = "omlx-conform", about = "oMLX conformance tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Replay golden HTTP exchanges and report every difference.
    Replay {
        /// Server address, e.g. http://127.0.0.1:8000; also the Host header.
        #[arg(long)]
        base_url: String,
        /// Connect to this Unix socket instead of the address of --base-url.
        #[arg(long)]
        uds: Option<PathBuf>,
        /// A .jsonl file or a directory of them.
        #[arg(long)]
        goldens: PathBuf,
        /// The masks file declaring volatile fields.
        #[arg(long)]
        masks: PathBuf,
        /// Write the received responses to this .jsonl file.
        #[arg(long)]
        emit: Option<PathBuf>,
        /// Longest wait for one response.
        #[arg(long, default_value_t = 60)]
        timeout_seconds: u64,
    },
    /// Run the EWP v1 conformance suite against a host.
    Ewp {
        /// The Unix socket of the host.
        #[arg(long)]
        uds: PathBuf,
        /// A generation model the host serves.
        #[arg(long)]
        model: String,
        /// An embedding model; without it the embeddings check is skipped.
        #[arg(long)]
        embedding_model: Option<String>,
        /// A rerank model; without it the rerank check is skipped.
        #[arg(long)]
        rerank_model: Option<String>,
    },
    /// Serve the fake EWP host until SIGTERM or SIGINT.
    EwpFake {
        /// The Unix socket to listen on.
        #[arg(long)]
        uds: PathBuf,
    },
}

async fn run(command: Command) -> Result<bool> {
    let mut stdout = std::io::stdout().lock();
    match command {
        Command::Replay {
            base_url,
            uds,
            goldens,
            masks,
            emit,
            timeout_seconds,
        } => {
            let target = Target::new(&base_url, uds)?;
            let masks_text =
                std::fs::read_to_string(&masks).with_context(|| masks.display().to_string())?;
            let masks = Masks::parse(&masks_text)?;
            let exchanges = golden::load(&goldens)?;
            let timeout = Duration::from_secs(timeout_seconds);
            let outcomes = replay(&target, &masks, &exchanges, timeout).await?;
            if let Some(path) = emit {
                let mut lines = String::new();
                for outcome in &outcomes {
                    lines.push_str(&serde_json::to_string(outcome)?);
                    lines.push('\n');
                }
                std::fs::write(&path, lines).with_context(|| path.display().to_string())?;
            }
            let mut different = 0;
            for outcome in &outcomes {
                different += usize::from(!outcome.differences.is_empty());
                for line in outcome.lines() {
                    writeln!(stdout, "{line}")?;
                }
            }
            writeln!(
                stdout,
                "replay: {} exchanges, {different} with differences",
                outcomes.len()
            )?;
            Ok(different == 0)
        }
        Command::Ewp {
            uds,
            model,
            embedding_model,
            rerank_model,
        } => {
            let options = SuiteOptions {
                model,
                embedding_model,
                rerank_model,
            };
            let results = ewp_suite::run(&EwpClient::new(uds), &options).await;
            for result in &results {
                writeln!(stdout, "{}", result.line())?;
            }
            writeln!(stdout, "{}", ewp_suite::summary(&results))?;
            Ok(results
                .iter()
                .all(|result| !matches!(result.verdict, Verdict::Fail(_))))
        }
        Command::EwpFake { uds } => {
            let listener = omlx_ewp::server::bind(&uds)?;
            writeln!(stdout, "listening {}", uds.display())?;
            stdout.flush()?;
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            axum::serve(listener, FakeHost::new().router())
                .with_graceful_shutdown(async move {
                    tokio::select! {
                        _ = terminate.recv() => {}
                        _ = interrupt.recv() => {}
                    }
                })
                .await?;
            std::fs::remove_file(&uds)?;
            Ok(true)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse().command).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("omlx-conform: {error:#}");
            ExitCode::from(2)
        }
    }
}
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp -p omlx-conform`
Expected: `replay` `test result: ok. 4 passed`, `ewp_suite` 4 passed, `cli` 2 passed; `masks` 5, `compare` 6, `golden` 4, and the `omlx-ewp` tests (6, 8, 4, 3) pass as before. Run it twice more; the counts must not change.

- [ ] **Step 6: Lint and build the binary the Python tasks use**

Run: `cd native && cargo fmt -p omlx-ewp -p omlx-conform --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-ewp -p omlx-conform --all-targets -- -D warnings && CARGO_BUILD_JOBS=2 cargo build -p omlx-conform && ls target/debug/omlx-conform`
Expected: no fmt output, clippy `Finished` without warnings, and `target/debug/omlx-conform` listed.

- [ ] **Step 7: Commit**

```bash
git add native/crates/omlx-conform/Cargo.toml \
  native/crates/omlx-conform/src/lib.rs \
  native/crates/omlx-conform/src/main.rs \
  native/crates/omlx-conform/src/replay.rs \
  native/crates/omlx-conform/src/ewp_suite.rs \
  native/crates/omlx-conform/tests/replay.rs \
  native/crates/omlx-conform/tests/ewp_suite.rs \
  native/crates/omlx-conform/tests/cli.rs
git commit -F - <<'EOF'
feat: add the omlx-conform replayer, EWP suite and fake host command

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 6: Tiny model builder

**Model:** haiku
**Chain:** contracts
**Depends on:** 5

**Files:**
- Create: `tests/conformance/tiny_model.py`
- Test: `tests/conformance/test_tiny_model.py`

**Interfaces:**
- Consumes: `mlx_lm.models.llama.{Model, ModelArgs}`, `mlx.core`, `tokenizers` from the reference env.
- Produces (Task 8 imports these): `MODEL_ID = "tiny-llama"`; `SPECIAL_TOKENS` (8 tokens, ids 0 to 7: pad, bos, eos, unk, system, user, assistant, end); `WORDS` (62 plain words, ids 8 to 69); `CHAT_TEMPLATE`; `model_args() -> llama.ModelArgs`; `build_tokenizer() -> tokenizers.Tokenizer`; `build_tiny_model(models_dir: Path, seed: int = 0) -> Path` (writes `<models_dir>/tiny-llama/` with `config.json`, `model.safetensors`, `tokenizer.json`, `tokenizer_config.json` and returns that folder).

Design R3: a real MLX CPU model built locally, nothing downloaded. Random weights from `mx.random.seed(seed)`; the `lm_head` rows of the special tokens are zeroed so greedy decoding stays on plain words. The output is byte-identical across runs, which the test pins with SHA-256 digests; the greedy continuation of "hello world" under the chat template is pinned too, because Task 8 compares it through two paths.

- [ ] **Step 1: Write the failing test**

`tests/conformance/test_tiny_model.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Tests for the tiny random llama checkpoint builder."""

import hashlib
import json

import mlx_lm
from mlx_lm.sample_utils import make_sampler

from tests.conformance.tiny_model import (
    MODEL_ID,
    SPECIAL_TOKENS,
    WORDS,
    build_tiny_model,
    build_tokenizer,
)

FILE_SHA256 = {
    "config.json": "bca2239f7484139a9c8e6295302d198a276c66593d30d1d792a67ce9616e2607",
    "model.safetensors": (
        "50fc244a3e1556440052bb43db4b3518d0e081b990d50b6bd5456fd1a91cd6fe"
    ),
    "tokenizer.json": (
        "5f6a467cd2eff0e003ac5b2fbf12395e0c1c58f4e566fd43d48f6d4dac4244f1"
    ),
    "tokenizer_config.json": (
        "d370f29bbaec858900dade47359031956613c6c0d38ea11cb076bef64b47d28c"
    ),
}
PROMPT = "<|bos|><|user|> hello world <|end|> <|assistant|>"
PROMPT_IDS = [1, 5, 44, 45, 7, 6]
GREEDY_IDS = [28, 56, 12, 50, 60, 12, 50, 60, 12, 66, 56, 56, 56, 56, 56, 56]
GREEDY_TEXT = (
    "uniform over echo assistant count echo assistant count echo what"
    " over over over over over over"
)


def test_build_is_byte_identical_across_runs(tmp_path):
    folder = build_tiny_model(tmp_path / "a")
    again = build_tiny_model(tmp_path / "b")
    assert folder == tmp_path / "a" / MODEL_ID
    digests = {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(folder.iterdir())
    }
    assert digests == FILE_SHA256
    for name in FILE_SHA256:
        assert (again / name).read_bytes() == (folder / name).read_bytes()


def test_config_describes_a_plain_llama(tmp_path):
    config = json.loads((build_tiny_model(tmp_path) / "config.json").read_text())
    assert config["model_type"] == "llama"
    assert (config["hidden_size"], config["num_hidden_layers"]) == (64, 2)
    assert (config["num_attention_heads"], config["num_key_value_heads"]) == (4, 2)
    assert config["vocab_size"] == len(SPECIAL_TOKENS) + len(WORDS) == 70
    assert (config["bos_token_id"], config["eos_token_id"]) == (1, 2)


def test_tokenizer_round_trips_words():
    tokenizer = build_tokenizer()
    encoding = tokenizer.encode("hello world zulu", add_special_tokens=False)
    assert encoding.ids == [44, 45, 33]
    assert tokenizer.decode(encoding.ids) == "hello world zulu"
    assert tokenizer.encode("unknownword", add_special_tokens=False).ids == [3]


def test_mlx_lm_loads_and_decodes_greedily(tmp_path):
    model, tokenizer = mlx_lm.load(str(build_tiny_model(tmp_path)))
    messages = [{"role": "user", "content": "hello world"}]
    prompt = tokenizer.apply_chat_template(
        messages, add_generation_prompt=True, tokenize=False
    )
    assert prompt == PROMPT
    ids = tokenizer.encode(prompt, add_special_tokens=False)
    assert ids == PROMPT_IDS
    steps = list(
        mlx_lm.stream_generate(
            model, tokenizer, ids, max_tokens=16, sampler=make_sampler(temp=0.0)
        )
    )
    assert [step.token for step in steps] == GREEDY_IDS
    assert "".join(step.text for step in steps) == GREEDY_TEXT
    assert all(token >= len(SPECIAL_TOKENS) for token in GREEDY_IDS)
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_tiny_model.py -q`
Expected: FAIL at collection with `ModuleNotFoundError: No module named 'tests.conformance.tiny_model'`.

- [ ] **Step 3: Implement the builder**

`tests/conformance/tiny_model.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Builder for the tiny random llama checkpoint used by conformance tests."""

import json
from dataclasses import asdict
from pathlib import Path

import mlx.core as mx
from mlx.utils import tree_flatten
from mlx_lm.models import llama
from tokenizers import Tokenizer, decoders, models, pre_tokenizers

MODEL_ID = "tiny-llama"

SPECIAL_TOKENS = (
    "<|pad|>",
    "<|bos|>",
    "<|eos|>",
    "<|unk|>",
    "<|system|>",
    "<|user|>",
    "<|assistant|>",
    "<|end|>",
)
WORDS = [
    "alpha",
    "bravo",
    "charlie",
    "delta",
    "echo",
    "foxtrot",
    "golf",
    "hotel",
    "india",
    "juliett",
    "kilo",
    "lima",
    "mike",
    "november",
    "oscar",
    "papa",
    "quebec",
    "romeo",
    "sierra",
    "tango",
    "uniform",
    "victor",
    "whiskey",
    "xray",
    "yankee",
    "zulu",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "hello",
    "world",
    "you",
    "are",
    "a",
    "helpful",
    "assistant",
    "the",
    "quick",
    "brown",
    "fox",
    "jumps",
    "over",
    "lazy",
    "dog",
    "say",
    "count",
    "to",
    "and",
    "please",
    "tell",
    "me",
    "what",
    "is",
    "this",
    "that",
]

CHAT_TEMPLATE = (
    "{{ bos_token }}"
    "{% for message in messages %}"
    "<|{{ message['role'] }}|> {{ message['content'] }} <|end|> "
    "{% endfor %}"
    "{% if add_generation_prompt %}<|assistant|>{% endif %}"
)


def model_args() -> llama.ModelArgs:
    """Return the architecture of the tiny model."""
    return llama.ModelArgs(
        model_type="llama",
        hidden_size=64,
        num_hidden_layers=2,
        intermediate_size=128,
        num_attention_heads=4,
        num_key_value_heads=2,
        rms_norm_eps=1e-5,
        vocab_size=len(SPECIAL_TOKENS) + len(WORDS),
        max_position_embeddings=2048,
        tie_word_embeddings=False,
    )


def build_tokenizer() -> Tokenizer:
    """Return the synthetic word-level tokenizer."""
    vocabulary = {token: i for i, token in enumerate((*SPECIAL_TOKENS, *WORDS))}
    tokenizer = Tokenizer(models.WordLevel(vocabulary, unk_token="<|unk|>"))
    tokenizer.pre_tokenizer = pre_tokenizers.WhitespaceSplit()
    tokenizer.decoder = decoders.WordPiece(prefix="##", cleanup=False)
    tokenizer.add_special_tokens(list(SPECIAL_TOKENS))
    return tokenizer


def build_tiny_model(models_dir: Path, seed: int = 0) -> Path:
    """Write the tiny checkpoint under ``models_dir`` and return its folder."""
    folder = Path(models_dir) / MODEL_ID
    folder.mkdir(parents=True, exist_ok=True)
    args = model_args()
    mx.random.seed(seed)
    model = llama.Model(args)
    weights = dict(tree_flatten(model.parameters()))
    # Zero logits for the special tokens keep greedy decoding on plain words.
    head = weights["lm_head.weight"]
    weights["lm_head.weight"] = mx.concatenate(
        [mx.zeros_like(head[: len(SPECIAL_TOKENS)]), head[len(SPECIAL_TOKENS) :]]
    )
    mx.eval(weights)
    mx.save_safetensors(str(folder / "model.safetensors"), weights)
    config = {k: v for k, v in asdict(args).items() if v is not None}
    config["eos_token_id"] = SPECIAL_TOKENS.index("<|eos|>")
    config["bos_token_id"] = SPECIAL_TOKENS.index("<|bos|>")
    (folder / "config.json").write_text(
        json.dumps(config, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    build_tokenizer().save(str(folder / "tokenizer.json"))
    tokenizer_config = {
        "tokenizer_class": "PreTrainedTokenizerFast",
        "bos_token": "<|bos|>",
        "eos_token": "<|eos|>",
        "pad_token": "<|pad|>",
        "unk_token": "<|unk|>",
        "chat_template": CHAT_TEMPLATE,
        "clean_up_tokenization_spaces": False,
    }
    (folder / "tokenizer_config.json").write_text(
        json.dumps(tokenizer_config, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return folder
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_tiny_model.py -q`
Expected: `4 passed`.

- [ ] **Step 5: Lint**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && ruff format --check tests/conformance/tiny_model.py tests/conformance/test_tiny_model.py && ruff check tests/conformance/tiny_model.py tests/conformance/test_tiny_model.py`
Expected: `2 files already formatted` and `All checks passed!` (ruff also prints a deprecation warning about top-level linter settings in `pyproject.toml`; ignore it).

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/tiny_model.py \
  tests/conformance/test_tiny_model.py
git commit -F - <<'EOF'
test: add the tiny random llama model builder

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 7: Golden HTTP recorder, Unix-socket server and OpenAPI snapshot

**Model:** sonnet
**Chain:** contracts
**Depends on:** 5, 6

**Files:**
- Create: `tests/conformance/recorder.py`
- Create: `tests/conformance/goldens/http/masks.json`
- Create (generated): `tests/conformance/goldens/http/openapi.json`
- Test: `tests/conformance/test_recorder.py`

**Interfaces:**
- Consumes: the `omlx-conform replay` command line of Task 5 (`--base-url`, `--uds`, `--goldens`, `--masks`, `--emit`; exit 0, 1 or 2; `--emit` lines are serialized `Outcome`s whose `response` member holds `status`, `headers` and `body` or `body_b64`); the masks format of Task 4.
- Produces (Tasks 8 to 10 use these):
  - Module constants `REPO_ROOT`, `GOLDEN_DIR` (`tests/conformance/goldens/http`), `OPENAPI_SNAPSHOT`, `MASKS_FILE`, `WEB_UI_DIR`.
  - `openapi_snapshot() -> str`; `python -m tests.conformance.recorder` writes it to stdout.
  - `serve_on_uds(app: ASGIApp, path: Path)` context manager: uvicorn (h11, lifespan off) on a Unix socket from a daemon thread; the socket listens before the context is entered; HTTP scopes get `client = ("testclient", 50000)` and `server = ("testserver", 80)`, the addresses a `TestClient` reports, so peer-based security decisions are the same as under `TestClient`.
  - Pytest plugin, loaded with `-p tests.conformance.recorder`: `--omlx-http-record=DIR` writes `DIR/<test module stem>.jsonl` (one exchange per line, ordered by node id then `seq`; compact JSON, `ensure_ascii=False`; request `method`, raw `target` with query, lower-cased `headers` as `[name, value]` pairs, `body` or `body_b64`; response `status`, `headers`, body, and `complete: false` when the test closed the stream early) and prints `omlx-http-record: <n> exchanges`; `--omlx-http-replay=DIR --omlx-conform=PATH` replays each exchange the running test makes through `omlx-conform replay` against the test's own app served with `serve_on_uds`, hands the received answer back to the test, prints every `DIFF` line and `omlx-http-replay: <n> exchanges, <d> differences`, and fails the session when there is a difference. Both modes together are a usage error (`choose --omlx-http-record or --omlx-http-replay`).

Only exchanges inside a running test and with an `http`/`https` URL are recorded; `seq` restarts at 0 for every test. In replay mode the request sent is the one the test makes now (it may differ from the recording, for example a fresh `previous_response_id`); only the answer is compared.

`masks.json` declares the volatile fields of the four R2 suites; it was derived by recording those suites twice and diffing the runs. Header `date`, `server` and `transfer-encoding` are ignored (uvicorn adds them, `TestClient` does not); `content-length` and `x-omlx-request-id` are compared by presence only.

- [ ] **Step 1: Write the failing tests**

`tests/conformance/test_recorder.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Tests for the golden HTTP recorder, its replay mode and the OpenAPI snapshot."""

import json
import subprocess
import sys
import tempfile
from collections.abc import Iterator
from pathlib import Path

import httpx
import pytest
from fastapi import FastAPI, Request

from tests.conformance.recorder import (
    OPENAPI_SNAPSHOT,
    REPO_ROOT,
    openapi_snapshot,
    serve_on_uds,
)

CONFORM = REPO_ROOT / "native" / "target" / "debug" / "omlx-conform"
SAMPLE_TEST = """
from fastapi import FastAPI
from fastapi.responses import Response
from fastapi.testclient import TestClient

app = FastAPI()


@app.get("/text")
def text():
    return {"word": "hello"}


@app.get("/bytes")
def raw():
    return Response(b"\\xff\\x00", media_type="application/octet-stream")


def test_two_calls():
    with TestClient(app) as client:
        assert client.get("/text?x=1").json() == {"word": "hello"}
        assert client.get("/bytes").content == b"\\xff\\x00"
"""


@pytest.fixture
def socket_dir() -> Iterator[Path]:
    # AF_UNIX paths are limited to about 100 bytes; pytest's tmp_path can exceed that.
    with tempfile.TemporaryDirectory(prefix="rec", dir="/tmp") as directory:
        yield Path(directory)


def run_pytest(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-m", "pytest", "-p", "no:cacheprovider", "-n", "0", *args],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        timeout=600,
    )


def test_openapi_snapshot_is_current():
    assert openapi_snapshot() == OPENAPI_SNAPSHOT.read_text(encoding="utf-8")


def test_openapi_snapshot_covers_the_public_surface():
    spec = json.loads(OPENAPI_SNAPSHOT.read_text(encoding="utf-8"))
    assert spec["info"]["version"] == "0"
    for path in ("/health", "/v1/chat/completions", "/v1/messages", "/admin/dashboard"):
        assert path in spec["paths"]
    assert not [path for path in spec["paths"] if path.startswith("/_engine/")]


def test_serve_on_uds_reports_the_testclient_peer(socket_dir):
    app = FastAPI()

    @app.get("/peer")
    async def peer(request: Request) -> list:
        return [request.client.host, request.client.port, request.url.netloc]

    socket = socket_dir / "peer.sock"
    with (
        serve_on_uds(app, socket),
        httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)), base_url="http://testserver"
        ) as client,
    ):
        assert client.get("/peer").json() == ["testclient", 50000, "testserver"]


def test_record_writes_every_exchange(socket_dir):
    sample = socket_dir / "test_sample.py"
    sample.write_text(SAMPLE_TEST, encoding="utf-8")
    out = socket_dir / "out"
    result = run_pytest(
        "-p", "tests.conformance.recorder", f"--omlx-http-record={out}", str(sample)
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert "omlx-http-record: 2 exchanges" in result.stdout
    records = [
        json.loads(line)
        for line in (out / "test_sample.jsonl").read_text(encoding="utf-8").splitlines()
    ]
    assert [
        (r["seq"], r["request"]["method"], r["request"]["target"]) for r in records
    ] == [
        (0, "GET", "/text?x=1"),
        (1, "GET", "/bytes"),
    ]
    assert {r["test"].rsplit("/", 1)[-1] for r in records} == {
        "test_sample.py::test_two_calls"
    }
    assert records[0]["response"]["status"] == 200
    assert records[0]["response"]["body"] == '{"word":"hello"}'
    assert records[0]["response"]["complete"] is True
    assert ["content-type", "application/json"] in records[0]["response"]["headers"]
    assert records[1]["response"]["body_b64"] == "/wA="
    assert "body" not in records[1]["response"]


def test_record_and_replay_options_are_exclusive():
    result = run_pytest(
        "-p",
        "tests.conformance.recorder",
        "--omlx-http-record=/tmp/a",
        "--omlx-http-replay=/tmp/b",
        "--collect-only",
        "tests/conformance/test_recorder.py",
    )
    assert result.returncode == 4
    assert "choose --omlx-http-record or --omlx-http-replay" in result.stderr


def replay(golden_dir: Path, test_file: str) -> subprocess.CompletedProcess:
    return run_pytest(
        "-p",
        "tests.conformance.recorder",
        f"--omlx-http-replay={golden_dir}",
        f"--omlx-conform={CONFORM}",
        test_file,
    )


needs_conform = pytest.mark.skipif(
    not CONFORM.exists(), reason=f"{CONFORM} is not built"
)


@needs_conform
def test_replay_of_a_fresh_recording_has_no_difference(socket_dir):
    sample = socket_dir / "test_sample.py"
    sample.write_text(SAMPLE_TEST, encoding="utf-8")
    goldens = socket_dir / "goldens"
    recorded = run_pytest(
        "-p", "tests.conformance.recorder", f"--omlx-http-record={goldens}", str(sample)
    )
    assert recorded.returncode == 0, recorded.stdout
    result = replay(goldens, str(sample))
    assert result.returncode == 0, result.stdout
    assert "omlx-http-replay: 2 exchanges, 0 differences" in result.stdout

    golden = goldens / "test_sample.jsonl"
    text = golden.read_text(encoding="utf-8")
    golden.write_text(text.replace("hello", "hullo"), encoding="utf-8")
    result = replay(goldens, str(sample))
    assert result.returncode == 1, result.stdout
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert len(diffs) == 1
    assert diffs[0].endswith(
        '::test_two_calls #0 GET /text?x=1: body /word: golden "hullo" != actual "hello"'
    )
    assert "omlx-http-replay: 2 exchanges, 1 differences" in result.stdout
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_recorder.py -q`
Expected: FAIL at collection with `ModuleNotFoundError: No module named 'tests.conformance.recorder'`.

- [ ] **Step 3: Implement the recorder and the masks file**

`tests/conformance/recorder.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Golden HTTP recorder: a pytest plugin, a Unix-socket server and the OpenAPI snapshot.

Load the plugin with ``-p tests.conformance.recorder``. ``--omlx-http-record=DIR``
writes every TestClient exchange of the run to ``DIR/<test module>.jsonl``.
``--omlx-http-replay=DIR`` sends every exchange through ``omlx-conform replay``
to the same app served on a Unix socket and compares the answer with the
recorded one.
"""

import base64
import contextlib
import copy
import json
import socket
import subprocess
import sys
import tempfile
import threading
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest
import uvicorn
from starlette import testclient
from starlette.testclient import _TestClientTransport
from starlette.types import ASGIApp, Receive, Scope, Send

# The HTTP client module the installed TestClient is built on (httpx2 or httpx).
httpx = testclient.httpx

REPO_ROOT = Path(__file__).resolve().parents[2]
GOLDEN_DIR = Path(__file__).resolve().parent / "goldens" / "http"
OPENAPI_SNAPSHOT = GOLDEN_DIR / "openapi.json"
MASKS_FILE = GOLDEN_DIR / "masks.json"

_TEST_CLIENT_PEER = ("testclient", 50000)
_TEST_CLIENT_SERVER = ("testserver", 80)


WEB_UI_DIR = REPO_ROOT / "apps" / "omlx-web"


def openapi_snapshot() -> str:
    """Return the public OpenAPI document as stable JSON text.

    The wheel ships ``omlx_web``, so its pages are part of the public surface.
    """
    if str(WEB_UI_DIR) not in sys.path:
        sys.path.insert(0, str(WEB_UI_DIR))
    from omlx.server import app

    spec = copy.deepcopy(app.openapi())
    spec["info"]["version"] = "0"
    return json.dumps(spec, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


class _TestClientScope:
    """Give a socket-served app the peer and server a TestClient reports."""

    def __init__(self, app: ASGIApp) -> None:
        self.app = app

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        if scope["type"] == "http":
            scope = {
                **scope,
                "client": _TEST_CLIENT_PEER,
                "server": _TEST_CLIENT_SERVER,
            }
        await self.app(scope, receive, send)


@contextlib.contextmanager
def serve_on_uds(app: ASGIApp, path: Path) -> Iterator[None]:
    """Serve ``app`` with uvicorn on the Unix socket ``path`` from a thread.

    Requests carry the peer and server addresses a TestClient reports. The
    socket listens before this returns, so a client can connect at once.
    """
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(str(path))
    listener.listen(128)
    server = uvicorn.Server(
        uvicorn.Config(
            _TestClientScope(app),
            lifespan="off",
            log_level="warning",
            loop="asyncio",
            http="h11",
            timeout_graceful_shutdown=5,
        )
    )
    thread = threading.Thread(
        target=server.run, kwargs={"sockets": [listener]}, daemon=True
    )
    thread.start()
    try:
        yield
    finally:
        server.should_exit = True
        thread.join()
        listener.close()


def _body_fields(body: bytes) -> dict[str, str]:
    try:
        return {"body": body.decode("utf-8")}
    except UnicodeDecodeError:
        return {"body_b64": base64.b64encode(body).decode("ascii")}


def _request_record(request: httpx.Request) -> dict[str, Any]:
    return {
        "method": request.method,
        "target": request.url.raw_path.decode("ascii"),
        "headers": [[k.lower(), v] for k, v in request.headers.multi_items()],
        **_body_fields(request.read()),
    }


class _RecordingStream(httpx.SyncByteStream):
    def __init__(self, inner: httpx.SyncByteStream, on_close: Any) -> None:
        self._inner = inner
        self._on_close = on_close
        self._chunks: list[bytes] = []
        self._complete = False

    def __iter__(self) -> Iterator[bytes]:
        for chunk in self._inner:
            self._chunks.append(chunk)
            yield chunk
        self._complete = True

    def close(self) -> None:
        self._inner.close()
        if self._on_close is not None:
            on_close, self._on_close = self._on_close, None
            on_close(b"".join(self._chunks), self._complete)


class HttpGoldens:
    """State of one recording or replaying pytest session."""

    def __init__(
        self, record_dir: Path | None, replay_dir: Path | None, conform: Path | None
    ) -> None:
        self.record_dir = record_dir
        self.replay_dir = replay_dir
        self.conform = conform
        self.nodeid = ""
        self.seq = 0
        self.records: dict[str, list[dict[str, Any]]] = {}
        self.goldens: dict[tuple[str, int], dict[str, Any]] = {}
        self.replayed = 0
        self.differences: list[str] = []
        self._stack = contextlib.ExitStack()
        self._sockets: dict[int, Path] = {}
        self._tmp = Path(tempfile.mkdtemp(prefix="omlx-http-"))
        self._original = _TestClientTransport.handle_request
        if replay_dir is not None:
            for path in sorted(replay_dir.glob("*.jsonl")):
                for line in path.read_text(encoding="utf-8").splitlines():
                    record = json.loads(line)
                    self.goldens[(record["test"], record["seq"])] = record

    def install(self) -> None:
        goldens = self
        original = self._original

        def handle_request(
            transport: _TestClientTransport, request: httpx.Request
        ) -> httpx.Response:
            if not goldens.nodeid or request.url.scheme not in ("http", "https"):
                return original(transport, request)
            seq = goldens.seq
            goldens.seq += 1
            if goldens.replay_dir is not None:
                return goldens._replay(transport, request, seq)
            return goldens._record(original(transport, request), request, seq)

        _TestClientTransport.handle_request = handle_request

    def uninstall(self) -> None:
        _TestClientTransport.handle_request = self._original

    def start_test(self, nodeid: str) -> None:
        self.nodeid = nodeid
        self.seq = 0

    def finish_test(self) -> None:
        self.nodeid = ""
        self._stack.close()
        self._sockets.clear()

    def _record(
        self, response: httpx.Response, request: httpx.Request, seq: int
    ) -> httpx.Response:
        nodeid = self.nodeid
        head = {
            "status": response.status_code,
            "headers": [[k.lower(), v] for k, v in response.headers.multi_items()],
        }

        def on_close(body: bytes, complete: bool) -> None:
            self.records.setdefault(nodeid, []).append(
                {
                    "test": nodeid,
                    "seq": seq,
                    "request": _request_record(request),
                    "response": {**head, **_body_fields(body), "complete": complete},
                }
            )

        response.stream = _RecordingStream(response.stream, on_close)
        return response

    def _socket_for(self, transport: _TestClientTransport) -> Path:
        key = id(transport.app)
        if key not in self._sockets:
            path = self._tmp / f"{len(self._sockets)}-{self.replayed}.sock"
            self._stack.enter_context(serve_on_uds(transport.app, path))
            self._sockets[key] = path
        return self._sockets[key]

    def _replay(
        self, transport: _TestClientTransport, request: httpx.Request, seq: int
    ) -> httpx.Response:
        golden = self.goldens.get((self.nodeid, seq))
        if golden is None:
            self.differences.append(f"DIFF {self.nodeid}#{seq}: no recorded exchange")
            return self._original(transport, request)
        case = self._tmp / "case.jsonl"
        actual = self._tmp / "actual.json"
        live = {**golden, "request": _request_record(request)}
        case.write_text(json.dumps(live) + "\n", encoding="utf-8")
        result = subprocess.run(
            [
                str(self.conform),
                "replay",
                "--base-url",
                "http://testserver",
                "--uds",
                str(self._socket_for(transport)),
                "--goldens",
                str(case),
                "--masks",
                str(MASKS_FILE),
                "--emit",
                str(actual),
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.replayed += 1
        if result.returncode != 0:
            self.differences.extend(
                line for line in result.stdout.splitlines() if line.startswith("DIFF")
            )
            if result.returncode != 1:
                self.differences.append(
                    f"DIFF {self.nodeid}#{seq}: replayer failed: {result.stderr.strip()}"
                )
                return self._original(transport, request)
        got = json.loads(actual.read_text(encoding="utf-8"))["response"]
        body = (
            got["body"].encode("utf-8")
            if "body" in got
            else base64.b64decode(got["body_b64"])
        )
        return httpx.Response(
            got["status"],
            headers=[(k, v) for k, v in got["headers"]],
            content=body,
            request=request,
        )

    def write(self) -> None:
        by_module: dict[str, list[dict[str, Any]]] = {}
        for nodeid in sorted(self.records):
            module = Path(nodeid.split("::", 1)[0]).stem
            by_module.setdefault(module, []).extend(
                sorted(self.records[nodeid], key=lambda record: record["seq"])
            )
        self.record_dir.mkdir(parents=True, exist_ok=True)
        for module, records in by_module.items():
            text = "".join(
                json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n"
                for record in records
            )
            (self.record_dir / f"{module}.jsonl").write_text(text, encoding="utf-8")


def pytest_addoption(parser: pytest.Parser) -> None:
    group = parser.getgroup("omlx-http-goldens")
    group.addoption("--omlx-http-record", type=Path, default=None)
    group.addoption("--omlx-http-replay", type=Path, default=None)
    group.addoption("--omlx-conform", type=Path, default=None)


def pytest_configure(config: pytest.Config) -> None:
    record_dir = config.getoption("--omlx-http-record")
    replay_dir = config.getoption("--omlx-http-replay")
    if record_dir is None and replay_dir is None:
        return
    if record_dir is not None and replay_dir is not None:
        raise pytest.UsageError("choose --omlx-http-record or --omlx-http-replay")
    conform = config.getoption("--omlx-conform")
    if replay_dir is not None and conform is None:
        raise pytest.UsageError("--omlx-http-replay needs --omlx-conform")
    goldens = HttpGoldens(record_dir, replay_dir, conform)
    goldens.install()
    config.stash[_GOLDENS] = goldens


_GOLDENS = pytest.StashKey[HttpGoldens]()


@pytest.hookimpl(wrapper=True)
def pytest_runtest_protocol(item: pytest.Item) -> Iterator[None]:
    goldens = item.config.stash.get(_GOLDENS, None)
    if goldens is None:
        return (yield)
    goldens.start_test(item.nodeid)
    try:
        return (yield)
    finally:
        goldens.finish_test()


def pytest_sessionfinish(session: pytest.Session) -> None:
    goldens = session.config.stash.get(_GOLDENS, None)
    if goldens is None:
        return
    goldens.uninstall()
    if goldens.record_dir is not None:
        goldens.write()
    elif goldens.differences:
        session.exitstatus = pytest.ExitCode.TESTS_FAILED


def pytest_terminal_summary(terminalreporter: Any, config: pytest.Config) -> None:
    goldens = config.stash.get(_GOLDENS, None)
    if goldens is None:
        return
    if goldens.record_dir is not None:
        count = sum(len(records) for records in goldens.records.values())
        terminalreporter.write_line(f"omlx-http-record: {count} exchanges")
        return
    for line in goldens.differences:
        terminalreporter.write_line(line)
    terminalreporter.write_line(
        f"omlx-http-replay: {goldens.replayed} exchanges, "
        f"{len(goldens.differences)} differences"
    )


if __name__ == "__main__":
    sys.stdout.write(openapi_snapshot())
```

`tests/conformance/goldens/http/masks.json`:

```json
{
  "version": 1,
  "ignore_response_headers": ["date", "server", "transfer-encoding"],
  "mask_response_headers": ["content-length", "x-omlx-request-id"],
  "rules": [
    {"path": "/health", "json": ["/pid"]},
    {"path": "/v1/models", "json": ["/data/*/created"]},
    {
      "path": "/admin/api/global-settings",
      "json": [
        "/base_path",
        "/cache/ssd_cache_dir",
        "/cache/ssd_cache_auto_size_bytes",
        "/model/model_dir",
        "/model/model_dirs/*",
        "/model/effective_model_dirs/*",
        "/system/available_memory_bytes",
        "/system/memory_guard_preview/*/ceiling_bytes",
        "/system/memory_guard_preview/*/dynamic_bytes",
        "/system/memory_guard_preview/*/free_bytes"
      ]
    },
    {
      "path": "/v1/chat/completions",
      "json": [
        "/id",
        "/created",
        "/usage/generation_tokens_per_second",
        "/usage/prompt_tokens_per_second",
        "/choices/*/message/tool_calls/*/id",
        "/choices/*/delta/tool_calls/*/id"
      ],
      "delta": ["/choices/*/delta/content", "/choices/*/delta/reasoning_content"]
    },
    {
      "path": "/v1/completions",
      "json": [
        "/id",
        "/created",
        "/usage/generation_tokens_per_second",
        "/usage/prompt_tokens_per_second"
      ],
      "delta": ["/choices/*/text"]
    },
    {
      "path": "/v1/messages",
      "json": ["/id", "/message/id", "/content/*/id", "/content_block/id"],
      "delta": ["/delta/text", "/delta/thinking", "/delta/partial_json"]
    },
    {"path": "/v1/rerank", "json": ["/id"]},
    {"path": "/v1/embeddings", "json": ["/id"]},
    {
      "path": "/v1/responses(/.*)?",
      "json": [
        "/id",
        "/created_at",
        "/previous_response_id",
        "/output/*/id",
        "/output/*/call_id",
        "/item/id",
        "/item/call_id",
        "/item_id",
        "/response/id",
        "/response/created_at",
        "/response/previous_response_id",
        "/response/output/*/id",
        "/response/output/*/call_id"
      ],
      "delta": ["/delta"]
    }
  ]
}
```

- [ ] **Step 4: Generate the OpenAPI snapshot**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m tests.conformance.recorder > tests/conformance/goldens/http/openapi.json 2>/dev/null && python -c "import json; d = json.load(open('tests/conformance/goldens/http/openapi.json')); print(len(d['paths']), d['info']['version'])" && sha256sum tests/conformance/goldens/http/openapi.json`
Expected: `142 0` and `9392446efec7d707c4ca2d19d1fe79b4b61a6ad644e6249aba61b286926db86b  tests/conformance/goldens/http/openapi.json` (12,696 lines). A different digest means the Python routes differ from `eb928ec`; then report the digest and the path count in the task report instead of editing any route. Then run `python -m tests.conformance.recorder 2>/dev/null | cmp - tests/conformance/goldens/http/openapi.json`; expected: no output (the snapshot is deterministic).

- [ ] **Step 5: Build `omlx-conform` and run the tests to verify they pass**

Run: `(cd native && CARGO_BUILD_JOBS=2 cargo build -p omlx-conform) && . /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_recorder.py -q -rs`
Expected: `6 passed` and no `SKIPPED` line (the replay test needs `native/target/debug/omlx-conform`).

- [ ] **Step 6: Lint**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && ruff format --check tests/conformance/recorder.py tests/conformance/test_recorder.py && ruff check tests/conformance/recorder.py tests/conformance/test_recorder.py`
Expected: `2 files already formatted` and `All checks passed!`.

- [ ] **Step 7: Commit**

```bash
git add tests/conformance/recorder.py \
  tests/conformance/test_recorder.py \
  tests/conformance/goldens/http/masks.json \
  tests/conformance/goldens/http/openapi.json
git commit -F - <<'EOF'
test: add the golden HTTP recorder and the OpenAPI snapshot

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 8: `ewp_host.py` around the unchanged `EnginePool`

**Model:** opus
**Chain:** contracts
**Depends on:** 5, 6, 7

**Files:**
- Create: `omlx/worker/ewp_host.py`
- Test: `tests/test_ewp_host.py`

**Interfaces:**
- Consumes: Task 6 `tests.conformance.tiny_model.{MODEL_ID, build_tiny_model}`; Task 7 `tests.conformance.recorder.{REPO_ROOT, serve_on_uds}`; Task 5 `omlx-conform ewp --uds <socket> --model <id>`; from the unchanged Python code: `EnginePool.get_entry(model_id)` (entry with `engine` and `in_use`), `await EnginePool.get_engine(model_id, _lease=True)`, `await EnginePool.release_engine(model_id)`, `EnginePool.get_status()` (`models` rows with `id`, `loaded`, `is_loading`, `pinned`, `estimated_size`, `actual_size`, `resident_estimated_size`; `current_model_memory`), `await EnginePool.request_unload(model_id, reason=..., abort_active=...)`, engine `stream_chat(messages, tools=..., **sampling)` / `stream_generate(prompt, **sampling)` (async iterators of `GenerationOutput`), `prepare_chat_prompt(messages, tools, chat_template_kwargs=...) -> (prompt, token_ids)`, `active_request_count()`, `EmbeddingEngine.embed(texts)`, `RerankerEngine.rerank(query, documents, top_n=...)`, `BaseNonStreamingEngine`, and the exceptions in `omlx/exceptions.py`; test doubles `MockEmbeddingEngineImpl` and `MockRerankerEngineImpl` from `tests/integration/test_server_endpoints.py`.
- Produces: `omlx.worker.ewp_host.create_ewp_router(get_pool: Callable[[], EnginePool], keepalive_seconds: float = 10.0) -> fastapi.APIRouter` with prefix `/_engine/v1` and `include_in_schema=False` (EWP never appears in the public OpenAPI document); constants `EWP_VERSION = 1`, `EWP_PREFIX`, `CAPABILITIES`. Track F mounts this router in worker mode; nothing mounts it in this track.

Behaviour (spec `docs/ewp/ewp-v1.md`, Task 1):
- `hello`: `host: "python"`, `pid: os.getpid()`, `mlx: mx.__version__`, `families: ["*"]`, the six capabilities.
- `POST /generations`: the body is validated with pydantic models that mirror the schema (400 `invalid_request` with `<field.path>: <pydantic message>`); a live id is 409 `duplicate_generation`. The stream yields `queued`; `loading` when the pool entry exists without an engine; then it leases the engine with `get_engine(model, _lease=True)` and releases it exactly once in a shielded `finally` (`anyio.CancelScope(shield=True)`), also when the client disconnects or the stream is cancelled before its first byte. Each `GenerationOutput` becomes one `out` (`finish_reason` only on the finished one, `tool_calls` passed through). While the engine is silent for `keepalive_seconds`, the host writes `: ka`. `DELETE` sets the generation's abort event; the stream then ends with `out` `finish_reason: "abort"`, empty text and the last usage. An engine stream that ends without a finished output gives `error` `internal` `engine stream ended early`. Exceptions map to codes: `ModelNotFoundError` -> `model_not_found` (404), `ModelTooLargeError`/`InsufficientMemoryError` -> `insufficient_memory` (507), `ModelUnavailableError`/`ModelLoadingError`/`ModelBusyError` -> `model_unavailable` (409), `PrefillMemoryExceededError` -> `prefill_memory_exceeded` (400), `SchedulerQueueFullError` -> `queue_full` (503), `RequestAbortedError` -> `aborted` (409), `InvalidRequestError` -> `invalid_request` (400), anything else `internal` (500); inside a stream they arrive as `error` events. An embedding or rerank model in a generation ends with `error` `invalid_request` `Model '<id>' is not a generation model`. The id is not passed to the engine: the engine chooses its own request id, so a client can reuse an EWP id while the engine still tears down an aborted run.
- `prepare`, `memory`, `models/{id}/evict`, `embeddings`, `rerank` map onto the pool calls above with the shapes of the schema; `config/apply` is 501 `unsupported`.

The tests run the router on a FastAPI app served by `serve_on_uds`: a `StubPool` with scripted stub engines for the protocol details, and a `tiny_host` fixture with the real `EnginePool` on the tiny model that also mounts the unchanged `omlx.server.app` at `/` on the same socket. `test_ewp_text_equals_the_public_chat_stream` is E7's text equality: the EWP text of a greedy 16-token generation equals the content reassembled from `/v1/chat/completions` with the same request, with equal finish reason and usage (6 prompt tokens, 16 completion tokens). `test_conformance_suite_passes_on_the_python_host` runs `omlx-conform ewp` against it and expects 12 passed, 2 skipped (no embedding or rerank model is loaded with the tiny model); it skips only when `native/target/debug/omlx-conform` is missing, so Step 4 builds it first.

- [ ] **Step 1: Write the failing tests**

`tests/test_ewp_host.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Tests for the EWP v1 host router."""

import asyncio
import json
import os
import subprocess
import tempfile
import threading
from collections.abc import Iterator
from pathlib import Path

import httpx
import mlx.core as mx
import pytest
from fastapi import FastAPI

import omlx.server as server
from omlx.engine.base import GenerationOutput
from omlx.engine_pool import EnginePool
from omlx.exceptions import (
    ModelLoadingError,
    ModelNotFoundError,
    ModelTooLargeError,
    SchedulerQueueFullError,
)
from omlx.worker.ewp_host import create_ewp_router
from tests.conformance.recorder import REPO_ROOT, serve_on_uds
from tests.conformance.tiny_model import MODEL_ID, build_tiny_model
from tests.integration.test_server_endpoints import (
    MockEmbeddingEngineImpl,
    MockRerankerEngineImpl,
)

CONFORM = REPO_ROOT / "native" / "target" / "debug" / "omlx-conform"
PREFIX = "/_engine/v1"
CHAT = {"type": "chat", "messages": [{"role": "user", "content": "hello world"}]}


def out(new_text: str, completion_tokens: int, finished: bool = False, **extra):
    return GenerationOutput(
        text="",
        new_text=new_text,
        prompt_tokens=3,
        completion_tokens=completion_tokens,
        finished=finished,
        finish_reason="length" if finished else None,
        **extra,
    )


class Gate:
    """A point where the stub engine waits until the test opens it."""

    def __init__(self) -> None:
        self.reached = threading.Event()
        self._loop: asyncio.AbstractEventLoop | None = None
        self._open: asyncio.Event | None = None

    async def wait(self) -> None:
        self._loop = asyncio.get_running_loop()
        self._open = asyncio.Event()
        self.reached.set()
        await self._open.wait()

    def open(self) -> None:
        assert self.reached.wait(10)
        self._loop.call_soon_threadsafe(self._open.set)


class StubEngine:
    """A generation engine that replays a script of outputs, gates and errors."""

    def __init__(self, script: list) -> None:
        self.script = script
        self.calls: list[tuple] = []
        self.active = 0
        self.closed = threading.Event()

    def active_request_count(self) -> int:
        return self.active

    async def _run(self):
        self.active += 1
        try:
            for step in self.script:
                if isinstance(step, Gate):
                    await step.wait()
                elif isinstance(step, Exception):
                    raise step
                else:
                    yield step
        finally:
            self.active -= 1
            self.closed.set()

    def stream_chat(self, messages, tools=None, **kwargs):
        self.calls.append(("chat", messages, tools, kwargs))
        return self._run()

    def stream_generate(self, prompt, **kwargs):
        self.calls.append(("completion", prompt, kwargs))
        return self._run()

    def prepare_chat_prompt(self, messages, tools=None, chat_template_kwargs=None):
        self.calls.append(("prepare", messages, tools, chat_template_kwargs))
        return "<prompt>", [5, 6, 7]


class StubEntry:
    def __init__(self) -> None:
        self.engine = None
        self.in_use = 0


class StubPool:
    """The part of EnginePool the host uses, backed by given engines."""

    def __init__(self, engines: dict) -> None:
        self.engines = engines
        self.entries = {model_id: StubEntry() for model_id in engines}
        self.load_error: Exception | None = None
        self.unload_result: bool | Exception = True
        self.unloads: list[tuple] = []

    def get_entry(self, model_id):
        return self.entries.get(model_id)

    async def get_engine(self, model_id, _lease=False):
        entry = self.entries.get(model_id)
        if entry is None:
            raise ModelNotFoundError(model_id, sorted(self.entries))
        if self.load_error is not None:
            raise self.load_error
        entry.engine = self.engines[model_id]
        entry.in_use += int(_lease)
        return entry.engine

    async def release_engine(self, model_id) -> None:
        self.entries[model_id].in_use -= 1

    def get_status(self):
        return {
            "current_model_memory": sum(
                700 for entry in self.entries.values() if entry.engine is not None
            ),
            "models": [
                {
                    "id": model_id,
                    "loaded": entry.engine is not None,
                    "is_loading": False,
                    "estimated_size": 1000,
                    "resident_estimated_size": 900,
                    "actual_size": 700 if entry.engine is not None else None,
                    "pinned": model_id == "llm",
                }
                for model_id, entry in self.entries.items()
            ],
        }

    async def request_unload(self, model_id, *, reason, abort_active):
        self.unloads.append((model_id, reason, abort_active))
        if isinstance(self.unload_result, Exception):
            raise self.unload_result
        if self.unload_result:
            self.entries[model_id].engine = None
        return self.unload_result


@pytest.fixture
def socket_dir() -> Iterator[Path]:
    # AF_UNIX paths are limited to about 100 bytes; pytest's tmp_path can exceed that.
    with tempfile.TemporaryDirectory(prefix="ewp", dir="/tmp") as directory:
        yield Path(directory)


class Host:
    def __init__(self, pool, client: httpx.Client, socket: Path) -> None:
        self.pool = pool
        self.client = client
        self.socket = socket

    def generate(self, body: dict) -> httpx.Response:
        return self.client.post(f"{PREFIX}/generations", json=body)

    def events(self, body: dict) -> list[tuple[str, dict]]:
        response = self.generate(body)
        assert response.status_code == 200, response.text
        return parse_events(response.text)


def parse_events(text: str) -> list[tuple[str, dict]]:
    events = []
    for frame in text.split("\n\n"):
        if frame.startswith("event: "):
            name, data = frame.split("\n", 1)
            events.append((name[len("event: ") :], json.loads(data[len("data: ") :])))
    return events


@pytest.fixture
def host_for(socket_dir):
    stack = []

    def start(pool, keepalive_seconds: float = 10.0) -> Host:
        app = FastAPI()
        app.include_router(create_ewp_router(lambda: pool, keepalive_seconds))
        socket = socket_dir / f"h{len(stack)}.sock"
        serving = serve_on_uds(app, socket)
        serving.__enter__()
        client = httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)),
            base_url="http://ewp",
            timeout=30,
        )
        stack.append((client, serving))
        return Host(pool, client, socket)

    yield start
    for client, serving in reversed(stack):
        client.close()
        serving.__exit__(None, None, None)


def request(generation_id: str, model: str = "llm", **sampling) -> dict:
    return {"id": generation_id, "model": model, "input": CHAT, "sampling": sampling}


def test_hello(host_for):
    host = host_for(StubPool({}))
    response = host.client.get(f"{PREFIX}/hello")
    assert response.status_code == 200
    assert response.json() == {
        "ewp": 1,
        "host": "python",
        "pid": os.getpid(),
        "mlx": mx.__version__,
        "families": ["*"],
        "capabilities": [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank",
        ],
    }


def test_generation_stream_is_exact(host_for):
    engine = StubEngine(
        [
            out("Hel", 1),
            out("lo", 2, finished=True, cached_tokens=2, tool_calls=[{"name": "f"}]),
        ]
    )
    host = host_for(StubPool({"llm": engine}))
    body = request("g1", max_tokens=5, temperature=0)
    body["input"] = {
        **CHAT,
        "tools": [{"type": "function"}],
        "chat_template_kwargs": {"k": 1},
    }
    response = host.generate(body)
    assert response.status_code == 200
    assert response.headers["content-type"] == "text/event-stream; charset=utf-8"
    assert response.headers["cache-control"] == "no-cache"
    assert response.text == (
        'event: queued\ndata: {"id":"g1","model":"llm"}\n\n'
        'event: loading\ndata: {"model":"llm"}\n\n'
        'event: out\ndata: {"new_text":"Hel","finished":false,"finish_reason":null,'
        '"prompt_tokens":3,"completion_tokens":1,"cached_tokens":0,"tool_calls":null}\n\n'
        'event: out\ndata: {"new_text":"lo","finished":true,"finish_reason":"length",'
        '"prompt_tokens":3,"completion_tokens":2,"cached_tokens":2,'
        '"tool_calls":[{"name":"f"}]}\n\n'
    )
    assert engine.calls == [
        (
            "chat",
            CHAT["messages"],
            [{"type": "function"}],
            {
                "max_tokens": 5,
                "temperature": 0.0,
                "chat_template_kwargs": {"k": 1},
            },
        )
    ]
    assert host.pool.entries["llm"].in_use == 0

    names = [name for name, _ in host.events(request("g2"))]
    assert names == ["queued", "out", "out"]
    assert engine.calls[1][3] == {}


def test_completion_input_and_unknown_fields(host_for):
    engine = StubEngine([out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}))
    body = {
        "id": "g1",
        "model": "llm",
        "input": {"type": "completion", "prompt": "once", "later": True},
        "sampling": {"stop": ["."], "seed": 7, "later": 1},
        "later": {"a": 1},
    }
    events = host.events(body)
    assert [name for name, _ in events] == ["queued", "loading", "out"]
    assert engine.calls == [("completion", "once", {"stop": ["."], "seed": 7})]


@pytest.mark.parametrize(
    ("body", "message"),
    [
        (b"{not json", ": Invalid JSON: key must be a string at line 1 column 2"),
        (
            json.dumps(request("has space")).encode(),
            "id: String should match pattern '^[A-Za-z0-9._:-]{1,128}$'",
        ),
        (
            json.dumps(
                {**request("g"), "input": {"type": "chat", "messages": []}}
            ).encode(),
            "input.chat.messages: List should have at least 1 item after validation, not 0",
        ),
        (
            json.dumps(request("g", max_tokens=0)).encode(),
            "sampling.max_tokens: Input should be greater than or equal to 1",
        ),
        (
            json.dumps({**request("g"), "input": {"type": "image"}}).encode(),
            "input: Input tag 'image' found using 'type' does not match any of the "
            "expected tags: 'chat', 'completion'",
        ),
    ],
)
def test_invalid_generation_requests(host_for, body, message):
    host = host_for(StubPool({"llm": StubEngine([])}))
    response = host.client.post(f"{PREFIX}/generations", content=body)
    assert response.status_code == 400
    assert response.json() == {"error": {"code": "invalid_request", "message": message}}
    assert host.pool.entries["llm"].in_use == 0


def test_duplicate_id_is_refused_while_live(host_for):
    gate = Gate()
    engine = StubEngine([gate, out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}))
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        assert gate.reached.wait(10)
        duplicate = host.generate(request("g1"))
        assert duplicate.status_code == 409
        assert duplicate.json() == {
            "error": {
                "code": "duplicate_generation",
                "message": "generation 'g1' is still running",
            }
        }
        gate.open()
        live.read()
    assert [name for name, _ in parse_events(live.text)] == ["queued", "loading", "out"]
    engine.script = [out("y", 1, finished=True)]
    assert [name for name, _ in host.events(request("g1"))] == ["queued", "out"]


@pytest.mark.parametrize(
    ("failure", "code", "message"),
    [
        (
            SchedulerQueueFullError(32, 32),
            "queue_full",
            "Scheduler waiting queue full: 32 >= 32",
        ),
        (RuntimeError("boom"), "internal", "boom"),
    ],
)
def test_engine_failure_becomes_an_error_event(host_for, failure, code, message):
    engine = StubEngine([out("a", 1), failure])
    host = host_for(StubPool({"llm": engine}))
    events = host.events(request("g1"))
    assert [name for name, _ in events] == ["queued", "loading", "out", "error"]
    assert events[-1][1] == {"code": code, "message": message}
    assert host.pool.entries["llm"].in_use == 0


def test_load_failure_and_unknown_model_become_error_events(host_for):
    pool = StubPool({"llm": StubEngine([])})
    host = host_for(pool)
    events = host.events(request("g1", model="nope"))
    assert events == [
        ("queued", {"id": "g1", "model": "nope"}),
        (
            "error",
            {
                "code": "model_not_found",
                "message": "Model 'nope' not found. Available models: llm",
            },
        ),
    ]
    pool.load_error = ModelTooLargeError("llm", 2048, 1024)
    events = host.events(request("g2"))
    assert events[-1][0] == "error"
    assert events[-1][1]["code"] == "insufficient_memory"
    assert events[-1][1]["message"] == str(pool.load_error)
    assert pool.entries["llm"].in_use == 0


def test_stream_that_ends_early_is_an_internal_error(host_for):
    host = host_for(StubPool({"llm": StubEngine([out("a", 1)])}))
    events = host.events(request("g1"))
    assert events[-1] == (
        "error",
        {"code": "internal", "message": "engine stream ended early"},
    )


def test_non_generation_model_is_refused_in_the_stream(host_for):
    host = host_for(StubPool({"embed": MockEmbeddingEngineImpl("embed")}))
    events = host.events(request("g1", model="embed"))
    assert events[-1] == (
        "error",
        {
            "code": "invalid_request",
            "message": "Model 'embed' is not a generation model",
        },
    )
    assert host.pool.entries["embed"].in_use == 0


def test_keepalive_comment_while_the_engine_is_silent(host_for):
    gate = Gate()
    engine = StubEngine([gate, out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}), keepalive_seconds=0.01)
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        received = ""
        for chunk in live.iter_text():
            received += chunk
            if ": ka\n\n" in received:
                gate.open()
    frames = received.split("\n\n")
    assert frames[0].startswith("event: queued")
    assert frames[1].startswith("event: loading")
    assert frames[2] == ": ka"
    assert frames[-2].startswith("event: out")
    assert set(frames[2:-2]) == {": ka"}


def test_delete_ends_a_blocked_generation_with_abort(host_for):
    gate = Gate()
    engine = StubEngine([out("a", 4, cached_tokens=1), gate])
    host = host_for(StubPool({"llm": engine}))
    assert host.client.delete(f"{PREFIX}/generations/never-started").status_code == 204
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        assert gate.reached.wait(10)
        for _ in range(2):
            deleted = host.client.delete(f"{PREFIX}/generations/g1")
            assert (deleted.status_code, deleted.content) == (204, b"")
        live.read()
    events = parse_events(live.text)
    assert [name for name, _ in events] == ["queued", "loading", "out", "out"]
    assert events[-1][1] == {
        "new_text": "",
        "finished": True,
        "finish_reason": "abort",
        "prompt_tokens": 3,
        "completion_tokens": 4,
        "cached_tokens": 1,
        "tool_calls": None,
    }
    assert engine.closed.wait(10)
    assert (engine.active, host.pool.entries["llm"].in_use) == (0, 0)


def test_dropped_connection_aborts_the_generation(host_for):
    gate = Gate()
    engine = StubEngine([out("a", 1), gate])
    host = host_for(StubPool({"llm": engine}))
    with host.client.stream("POST", f"{PREFIX}/generations", json=request("g1")):
        assert gate.reached.wait(10)
        assert host.pool.entries["llm"].in_use == 1
    assert engine.closed.wait(10)
    memory = host.client.get(f"{PREFIX}/memory").json()
    assert (memory["models"][0]["leases"], memory["models"][0]["active"]) == (0, 0)
    engine.script = [out("b", 1, finished=True)]
    assert [name for name, _ in host.events(request("g1"))] == ["queued", "out"]


async def test_disconnect_before_the_first_byte_frees_the_id():
    pool = StubPool({"llm": StubEngine([out("a", 1, finished=True)])})
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: pool))
    body = json.dumps(request("g1")).encode()

    async def call(messages: list[dict]) -> list[dict]:
        sent = []

        async def receive() -> dict:
            return messages.pop(0) if messages else {"type": "http.disconnect"}

        async def send(message: dict) -> None:
            sent.append(message)

        scope = {
            "type": "http",
            "asgi": {"version": "3.0", "spec_version": "2.3"},
            "http_version": "1.1",
            "method": "POST",
            "scheme": "http",
            "path": f"{PREFIX}/generations",
            "raw_path": f"{PREFIX}/generations".encode(),
            "query_string": b"",
            "root_path": "",
            "headers": [(b"content-type", b"application/json")],
            "client": ("testclient", 50000),
            "server": ("testserver", 80),
        }
        await app(scope, receive, send)
        return sent

    await call([{"type": "http.request", "body": body, "more_body": False}])
    assert pool.entries["llm"].in_use == 0
    again = await call(
        [
            {"type": "http.request", "body": body, "more_body": False},
            {"type": "http.request", "body": b"", "more_body": False},
        ]
    )
    assert again[0]["status"] == 200


def test_prepare(host_for):
    engine = StubEngine([])
    pool = StubPool({"llm": engine, "embed": MockEmbeddingEngineImpl("embed")})
    host = host_for(pool)
    body = {"model": "llm", "input": {**CHAT, "chat_template_kwargs": {"k": 1}}}
    response = host.client.post(f"{PREFIX}/prepare", json=body)
    assert response.status_code == 200
    assert response.json() == {
        "prompt": "<prompt>",
        "prompt_tokens": 3,
        "token_ids": [5, 6, 7],
    }
    assert engine.calls == [("prepare", CHAT["messages"], None, {"k": 1})]
    assert pool.entries["llm"].in_use == 0

    unsupported = host.client.post(f"{PREFIX}/prepare", json={**body, "model": "embed"})
    assert unsupported.status_code == 501
    assert unsupported.json()["error"]["code"] == "unsupported"
    assert pool.entries["embed"].in_use == 0

    missing = host.client.post(f"{PREFIX}/prepare", json={**body, "model": "nope"})
    assert (missing.status_code, missing.json()["error"]["code"]) == (
        404,
        "model_not_found",
    )

    completion = {"model": "llm", "input": {"type": "completion", "prompt": "x"}}
    refused = host.client.post(f"{PREFIX}/prepare", json=completion)
    assert (refused.status_code, refused.json()["error"]["code"]) == (
        400,
        "invalid_request",
    )


def test_memory(host_for):
    engine = StubEngine([])
    pool = StubPool({"llm": engine, "other": StubEngine([])})
    pool.entries["llm"].engine = engine
    pool.entries["llm"].in_use = 2
    engine.active = 1
    host = host_for(pool)
    response = host.client.get(f"{PREFIX}/memory")
    assert response.status_code == 200
    assert response.json() == {
        "resident_bytes": 700,
        "reserved_bytes": 0,
        "models": [
            {
                "id": "llm",
                "loaded": True,
                "loading": False,
                "pinned": True,
                "estimated_bytes": 1000,
                "resident_bytes": 700,
                "leases": 2,
                "active": 1,
            },
            {
                "id": "other",
                "loaded": False,
                "loading": False,
                "pinned": False,
                "estimated_bytes": 1000,
                "resident_bytes": 0,
                "leases": 0,
                "active": 0,
            },
        ],
    }


def test_evict(host_for):
    pool = StubPool({"llm": StubEngine([])})
    host = host_for(pool)
    response = host.client.post(f"{PREFIX}/models/llm/evict")
    assert (response.status_code, response.json()) == (
        200,
        {"id": "llm", "evicted": True},
    )
    pool.unload_result = False
    response = host.client.post(
        f"{PREFIX}/models/llm/evict", json={"abort_active": True}
    )
    assert (response.status_code, response.json()) == (
        200,
        {"id": "llm", "evicted": False},
    )
    assert pool.unloads == [("llm", "ewp evict", False), ("llm", "ewp evict", True)]

    pool.unload_result = ModelLoadingError("llm")
    response = host.client.post(f"{PREFIX}/models/llm/evict")
    assert response.status_code == 409
    assert response.json() == {
        "error": {
            "code": "model_unavailable",
            "message": "Model 'llm' is already being loaded",
        }
    }
    missing = host.client.post(f"{PREFIX}/models/nope/evict")
    assert missing.status_code == 404
    assert missing.json() == {
        "error": {"code": "model_not_found", "message": "Model 'nope' not found"}
    }


def test_embeddings_and_rerank(host_for):
    pool = StubPool(
        {
            "embed": MockEmbeddingEngineImpl("embed"),
            "rank": MockRerankerEngineImpl("rank"),
        }
    )
    host = host_for(pool)
    embedded = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "embed", "input": ["a", "b"]}
    )
    assert embedded.status_code == 200
    assert embedded.json() == {
        "embeddings": [[0.1, 0.2, 0.3], [0.1, 0.2, 0.3]],
        "total_tokens": 10,
        "dimensions": 3,
    }
    ranked = host.client.post(
        f"{PREFIX}/rerank",
        json={"model": "rank", "query": "q", "documents": ["a", "b", "c"], "top_n": 2},
    )
    assert ranked.status_code == 200
    assert ranked.json() == {
        "scores": [0.9, 0.7, 0.5],
        "indices": [0, 1],
        "total_tokens": 60,
    }
    wrong = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "rank", "input": ["a"]}
    )
    assert wrong.status_code == 400
    assert wrong.json() == {
        "error": {
            "code": "invalid_request",
            "message": "Model 'rank' is not an embedding model",
        }
    }
    wrong = host.client.post(
        f"{PREFIX}/rerank", json={"model": "embed", "query": "q", "documents": ["a"]}
    )
    assert wrong.json()["error"]["message"] == "Model 'embed' is not a reranker model"
    empty = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "embed", "input": []}
    )
    assert (empty.status_code, empty.json()["error"]["code"]) == (
        400,
        "invalid_request",
    )
    assert {entry.in_use for entry in pool.entries.values()} == {0}


def test_config_apply_is_reserved_and_routes_stay_out_of_openapi(host_for):
    host = host_for(StubPool({}))
    response = host.client.post(f"{PREFIX}/config/apply", json={})
    assert response.status_code == 501
    assert response.json() == {
        "error": {
            "code": "unsupported",
            "message": "config/apply is not implemented by this host",
        }
    }
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: host.pool))
    assert app.openapi()["paths"] == {}


@pytest.fixture
def tiny_host(socket_dir, monkeypatch):
    """The real pool with the tiny model, serving EWP and the public API on one socket."""
    build_tiny_model(socket_dir / "models")
    pool = EnginePool()
    pool.discover_models([str(socket_dir / "models")])
    monkeypatch.setattr(server._server_state, "engine_pool", pool)
    monkeypatch.setattr(server._server_state, "default_model", MODEL_ID)
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: pool))

    @app.post("/_test/shutdown")
    async def shutdown() -> None:
        await pool.shutdown()

    app.mount("/", server.app)
    socket = socket_dir / "tiny.sock"
    with (
        serve_on_uds(app, socket),
        httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)),
            base_url="http://testserver",
            timeout=60,
        ) as client,
    ):
        yield Host(pool, client, socket)
        assert client.post("/_test/shutdown").status_code == 200


def test_ewp_text_equals_the_public_chat_stream(tiny_host):
    events = tiny_host.events(
        request("g1", model=MODEL_ID, max_tokens=16, temperature=0)
    )
    assert [name for name, _ in events[:2]] == ["queued", "loading"]
    outs = [data for name, data in events if name == "out"]
    assert len(outs) == len(events) - 2
    ewp_text = "".join(data["new_text"] for data in outs)
    assert outs[-1]["finished"] is True
    assert (outs[-1]["prompt_tokens"], outs[-1]["completion_tokens"]) == (6, 16)

    response = tiny_host.client.post(
        "/v1/chat/completions",
        json={
            "model": MODEL_ID,
            "messages": CHAT["messages"],
            "max_tokens": 16,
            "temperature": 0,
            "stream": True,
            "stream_options": {"include_usage": True},
        },
    )
    assert response.status_code == 200
    chunks = [
        json.loads(line[len("data: ") :])
        for line in response.text.splitlines()
        if line.startswith("data: {")
    ]
    chat_text = "".join(
        choice["delta"].get("content") or ""
        for chunk in chunks
        for choice in chunk["choices"]
    )
    finish = [
        choice["finish_reason"]
        for chunk in chunks
        for choice in chunk["choices"]
        if choice.get("finish_reason")
    ]
    usage = [chunk["usage"] for chunk in chunks if chunk.get("usage")][-1]
    assert ewp_text == chat_text
    assert len(ewp_text.split()) == 16
    assert finish == [outs[-1]["finish_reason"]]
    assert (usage["prompt_tokens"], usage["completion_tokens"]) == (6, 16)

    prepared = tiny_host.client.post(
        f"{PREFIX}/prepare", json={"model": MODEL_ID, "input": CHAT}
    ).json()
    assert prepared == {
        "prompt": "<|bos|><|user|> hello world <|end|> <|assistant|>",
        "prompt_tokens": 6,
        "token_ids": [1, 5, 44, 45, 7, 6],
    }


def test_conformance_suite_passes_on_the_python_host(tiny_host):
    if not CONFORM.exists():
        pytest.skip(f"{CONFORM} is not built")
    result = subprocess.run(
        [str(CONFORM), "ewp", "--uds", str(tiny_host.socket), "--model", MODEL_ID],
        capture_output=True,
        text=True,
        timeout=300,
    )
    assert result.stdout.splitlines() == [
        "ok hello",
        "ok memory_shape",
        "ok generation_greedy",
        "ok generation_deterministic",
        "ok completion_input",
        "ok unknown_model",
        "ok invalid_request",
        "ok duplicate_id",
        "ok delete_aborts",
        "ok drop_aborts",
        "ok prepare",
        "ok evict",
        "skip embeddings: no --embedding-model",
        "skip rerank: no --rerank-model",
        "ewp conformance: 12 passed, 2 skipped, 0 failed",
    ]
    assert result.returncode == 0
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/test_ewp_host.py -q`
Expected: FAIL at collection with `ModuleNotFoundError: No module named 'omlx.worker.ewp_host'`.

- [ ] **Step 3: Implement the host**

`omlx/worker/ewp_host.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Engine Worker Protocol v1 host: an ASGI router around the engine pool."""

import asyncio
import json
import os
from collections.abc import AsyncIterator, Callable
from typing import Annotated, Any, Literal

import anyio
import mlx.core as mx
from fastapi import APIRouter, Request
from fastapi.responses import JSONResponse, Response, StreamingResponse
from pydantic import BaseModel, Field, ValidationError
from starlette.types import Receive, Scope, Send

from ..engine.base import BaseNonStreamingEngine
from ..engine.embedding import EmbeddingEngine
from ..engine.reranker import RerankerEngine
from ..engine_pool import EnginePool
from ..exceptions import (
    InsufficientMemoryError,
    InvalidRequestError,
    ModelBusyError,
    ModelLoadingError,
    ModelNotFoundError,
    ModelTooLargeError,
    ModelUnavailableError,
    PrefillMemoryExceededError,
    RequestAbortedError,
    SchedulerQueueFullError,
)

EWP_VERSION = 1
EWP_PREFIX = "/_engine/v1"
CAPABILITIES = ["generations", "prepare", "memory", "evict", "embeddings", "rerank"]

_ERROR_CODES: tuple[tuple[type[Exception], str, int], ...] = (
    (ModelNotFoundError, "model_not_found", 404),
    (ModelTooLargeError, "insufficient_memory", 507),
    (InsufficientMemoryError, "insufficient_memory", 507),
    (ModelUnavailableError, "model_unavailable", 409),
    (ModelLoadingError, "model_unavailable", 409),
    (ModelBusyError, "model_unavailable", 409),
    (PrefillMemoryExceededError, "prefill_memory_exceeded", 400),
    (SchedulerQueueFullError, "queue_full", 503),
    (RequestAbortedError, "aborted", 409),
    (InvalidRequestError, "invalid_request", 400),
)

_ID = Annotated[str, Field(pattern=r"^[A-Za-z0-9._:-]{1,128}$")]


class _ChatInput(BaseModel):
    type: Literal["chat"]
    messages: list[dict[str, Any]] = Field(min_length=1)
    tools: list[dict[str, Any]] | None = None
    chat_template_kwargs: dict[str, Any] | None = None


class _CompletionInput(BaseModel):
    type: Literal["completion"]
    prompt: str


class _Sampling(BaseModel):
    max_tokens: int | None = Field(default=None, ge=1)
    temperature: float | None = Field(default=None, ge=0)
    top_p: float | None = None
    top_k: int | None = None
    min_p: float | None = None
    repetition_penalty: float | None = None
    presence_penalty: float | None = None
    frequency_penalty: float | None = None
    stop: list[str] | None = None
    seed: int | None = None


class _GenerationRequest(BaseModel):
    id: _ID
    model: str = Field(min_length=1)
    input: Annotated[_ChatInput | _CompletionInput, Field(discriminator="type")]
    sampling: _Sampling = _Sampling()


class _PrepareRequest(BaseModel):
    model: str = Field(min_length=1)
    input: _ChatInput


class _EvictRequest(BaseModel):
    abort_active: bool = False


class _EmbeddingsRequest(BaseModel):
    model: str = Field(min_length=1)
    input: list[str] = Field(min_length=1)


class _RerankRequest(BaseModel):
    model: str = Field(min_length=1)
    query: str
    documents: list[str] = Field(min_length=1)
    top_n: int | None = Field(default=None, ge=1)


def _error(code: str, message: str, status: int) -> JSONResponse:
    return JSONResponse({"error": {"code": code, "message": message}}, status)


def _classify(exc: Exception) -> tuple[str, int]:
    for kind, code, status in _ERROR_CODES:
        if isinstance(exc, kind):
            return code, status
    return "internal", 500


def _exception_response(exc: Exception) -> JSONResponse:
    code, status = _classify(exc)
    return _error(code, str(exc), status)


async def _parse(request: Request, model: type[BaseModel]) -> BaseModel | JSONResponse:
    try:
        return model.model_validate_json(await request.body() or b"{}")
    except ValidationError as exc:
        first = exc.errors()[0]
        where = ".".join(str(part) for part in first["loc"])
        return _error("invalid_request", f"{where}: {first['msg']}", 400)


def _sse(event: str, data: dict[str, Any]) -> bytes:
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":"))
    return f"event: {event}\ndata: {payload}\n\n".encode()


async def _next_output(stream: AsyncIterator[Any]) -> Any:
    try:
        return await stream.__anext__()
    except StopAsyncIteration:
        return None


class _GenerationResponse(StreamingResponse):
    """An event stream that reports its end, even when it never started."""

    def __init__(self, content: AsyncIterator[bytes], on_close: Callable[[], object]):
        super().__init__(
            content,
            media_type="text/event-stream",
            headers={"cache-control": "no-cache"},
        )
        self._on_close = on_close

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        try:
            await super().__call__(scope, receive, send)
        finally:
            self._on_close()


def create_ewp_router(
    get_pool: Callable[[], EnginePool], keepalive_seconds: float = 10.0
) -> APIRouter:
    """Return the EWP v1 routes served by the pool that ``get_pool`` returns."""
    router = APIRouter(prefix=EWP_PREFIX, include_in_schema=False)
    aborts: dict[str, asyncio.Event] = {}

    @router.get("/hello")
    async def hello() -> dict[str, Any]:
        return {
            "ewp": EWP_VERSION,
            "host": "python",
            "pid": os.getpid(),
            "mlx": mx.__version__,
            "families": ["*"],
            "capabilities": CAPABILITIES,
        }

    async def events(
        body: _GenerationRequest, abort: asyncio.Event
    ) -> AsyncIterator[bytes]:
        pool = get_pool()
        stream: AsyncIterator[Any] | None = None
        pending: asyncio.Task[Any] | None = None
        abort_wait = asyncio.ensure_future(abort.wait())
        leased = False
        usage = {"prompt_tokens": 0, "completion_tokens": 0, "cached_tokens": 0}
        try:
            yield _sse("queued", {"id": body.id, "model": body.model})
            entry = pool.get_entry(body.model)
            if entry is not None and entry.engine is None:
                yield _sse("loading", {"model": body.model})
            engine = await pool.get_engine(body.model, _lease=True)
            leased = True
            if isinstance(engine, BaseNonStreamingEngine):
                yield _sse(
                    "error",
                    {
                        "code": "invalid_request",
                        "message": f"Model '{body.model}' is not a generation model",
                    },
                )
                return
            # The engine picks its own request id: a client may reuse an EWP id
            # while the engine still tears down the aborted run that carried it.
            kwargs = body.sampling.model_dump(exclude_none=True)
            if isinstance(body.input, _ChatInput):
                if body.input.chat_template_kwargs is not None:
                    kwargs["chat_template_kwargs"] = body.input.chat_template_kwargs
                stream = engine.stream_chat(
                    body.input.messages, tools=body.input.tools, **kwargs
                )
            else:
                stream = engine.stream_generate(body.input.prompt, **kwargs)
            while True:
                pending = asyncio.ensure_future(_next_output(stream))
                while True:
                    done, _ = await asyncio.wait(
                        {pending, abort_wait},
                        timeout=keepalive_seconds,
                        return_when=asyncio.FIRST_COMPLETED,
                    )
                    if done:
                        break
                    yield b": ka\n\n"
                if pending not in done:
                    yield _sse(
                        "out",
                        {
                            "new_text": "",
                            "finished": True,
                            "finish_reason": "abort",
                            **usage,
                            "tool_calls": None,
                        },
                    )
                    return
                output = pending.result()
                pending = None
                if output is None:
                    yield _sse(
                        "error",
                        {"code": "internal", "message": "engine stream ended early"},
                    )
                    return
                usage = {
                    "prompt_tokens": output.prompt_tokens,
                    "completion_tokens": output.completion_tokens,
                    "cached_tokens": output.cached_tokens,
                }
                yield _sse(
                    "out",
                    {
                        "new_text": output.new_text,
                        "finished": output.finished,
                        "finish_reason": output.finish_reason
                        if output.finished
                        else None,
                        **usage,
                        "tool_calls": output.tool_calls,
                    },
                )
                if output.finished:
                    return
        except Exception as exc:
            code, _ = _classify(exc)
            yield _sse("error", {"code": code, "message": str(exc)})
        finally:
            # Starlette's cancelled response scope would cancel this cleanup again.
            with anyio.CancelScope(shield=True):
                abort_wait.cancel()
                if pending is not None and not pending.done():
                    pending.cancel()
                    await asyncio.wait({pending})
                if stream is not None:
                    await stream.aclose()
                if leased:
                    await pool.release_engine(body.model)

    @router.post("/generations")
    async def generations(request: Request) -> Response:
        body = await _parse(request, _GenerationRequest)
        if isinstance(body, JSONResponse):
            return body
        if body.id in aborts:
            return _error(
                "duplicate_generation", f"generation '{body.id}' is still running", 409
            )
        abort = asyncio.Event()
        aborts[body.id] = abort
        return _GenerationResponse(
            events(body, abort), lambda: aborts.pop(body.id, None)
        )

    @router.delete("/generations/{generation_id}")
    async def delete_generation(generation_id: str) -> Response:
        abort = aborts.get(generation_id)
        if abort is not None:
            abort.set()
        return Response(status_code=204)

    @router.post("/prepare")
    async def prepare(request: Request) -> Response:
        body = await _parse(request, _PrepareRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            prepare_chat_prompt = getattr(engine, "prepare_chat_prompt", None)
            if prepare_chat_prompt is None:
                return _error(
                    "unsupported", f"model '{body.model}' cannot prepare prompts", 501
                )
            prompt, token_ids = prepare_chat_prompt(
                body.input.messages,
                body.input.tools,
                chat_template_kwargs=body.input.chat_template_kwargs,
            )
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "prompt": prompt,
                "prompt_tokens": len(token_ids),
                "token_ids": [int(token) for token in token_ids],
            }
        )

    @router.get("/memory")
    async def memory() -> dict[str, Any]:
        pool = get_pool()
        status = pool.get_status()
        rows = []
        reserved = 0
        for row in status["models"]:
            entry = pool.get_entry(row["id"])
            loaded = row["loaded"]
            if row["is_loading"]:
                reserved += row["resident_estimated_size"]
            rows.append(
                {
                    "id": row["id"],
                    "loaded": loaded,
                    "loading": row["is_loading"],
                    "pinned": row["pinned"],
                    "estimated_bytes": row["estimated_size"],
                    "resident_bytes": (
                        row["actual_size"] or row["resident_estimated_size"]
                        if loaded
                        else 0
                    ),
                    "leases": entry.in_use,
                    "active": entry.engine.active_request_count() if loaded else 0,
                }
            )
        return {
            "resident_bytes": status["current_model_memory"],
            "reserved_bytes": reserved,
            "models": rows,
        }

    @router.post("/models/{model_id}/evict")
    async def evict(model_id: str, request: Request) -> Response:
        body = await _parse(request, _EvictRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        if pool.get_entry(model_id) is None:
            return _error("model_not_found", f"Model '{model_id}' not found", 404)
        try:
            evicted = await pool.request_unload(
                model_id, reason="ewp evict", abort_active=body.abort_active
            )
        except Exception as exc:
            return _exception_response(exc)
        return JSONResponse({"id": model_id, "evicted": evicted})

    @router.post("/embeddings")
    async def embeddings(request: Request) -> Response:
        body = await _parse(request, _EmbeddingsRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            if not isinstance(engine, EmbeddingEngine):
                return _error(
                    "invalid_request",
                    f"Model '{body.model}' is not an embedding model",
                    400,
                )
            output = await engine.embed(body.input)
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "embeddings": output.embeddings,
                "total_tokens": output.total_tokens,
                "dimensions": output.dimensions,
            }
        )

    @router.post("/rerank")
    async def rerank(request: Request) -> Response:
        body = await _parse(request, _RerankRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            if not isinstance(engine, RerankerEngine):
                return _error(
                    "invalid_request",
                    f"Model '{body.model}' is not a reranker model",
                    400,
                )
            output = await engine.rerank(body.query, body.documents, top_n=body.top_n)
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "scores": output.scores,
                "indices": output.indices,
                "total_tokens": output.total_tokens,
            }
        )

    @router.post("/config/apply")
    async def config_apply() -> Response:
        return _error(
            "unsupported", "config/apply is not implemented by this host", 501
        )

    return router
```

- [ ] **Step 4: Build `omlx-conform` and run the tests to verify they pass**

Run: `(cd native && CARGO_BUILD_JOBS=2 cargo build -p omlx-conform) && . /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/test_ewp_host.py -q -rs 2>/dev/null | grep -E "passed|failed|SKIPPED"`
Expected: `25 passed` and no `SKIPPED` line, in about 15 s. Run it twice more; the result must not change.

- [ ] **Step 5: Check that the R2 suites are unaffected**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py -q 2>/dev/null | tail -1`
Expected: `288 passed, 3 skipped`.

- [ ] **Step 6: Lint**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && ruff format --check omlx/worker/ewp_host.py tests/test_ewp_host.py && ruff check omlx/worker/ewp_host.py tests/test_ewp_host.py`
Expected: `2 files already formatted` and `All checks passed!`.

- [ ] **Step 7: Commit**

```bash
git add omlx/worker/ewp_host.py \
  tests/test_ewp_host.py
git commit -F - <<'EOF'
feat: serve EWP v1 from the Python engine pool

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 9: Recorded HTTP goldens and the E2 replay

**Model:** sonnet
**Chain:** contracts
**Depends on:** 7, 8

**Files:**
- Create (generated): `tests/conformance/goldens/http/test_api_auth.jsonl`, `tests/conformance/goldens/http/test_server_endpoints.jsonl`, `tests/conformance/goldens/http/test_server_queue_full_handler.jsonl`, `tests/conformance/goldens/http/test_sse_keepalive.jsonl`
- Modify: `tests/conformance/test_recorder.py` (import block and two tests appended)

**Interfaces:**
- Consumes (Task 7): the plugin options `-p tests.conformance.recorder --omlx-http-record=DIR` and `--omlx-http-replay=DIR --omlx-conform=PATH`, `GOLDEN_DIR`, `masks.json`; in `test_recorder.py` the helpers `replay(golden_dir: Path, test_file: str) -> subprocess.CompletedProcess`, the `needs_conform` marker and the `socket_dir` fixture defined in Task 7.
- Produces: the committed goldens of the four R2 suites (design R2, R3: they come from the existing HTTP suites with their mock engines). Track F replays them through the front door with the same plugin.

The goldens are raw recordings: ids, timestamps, temporary paths in `/admin/api/global-settings` and similar values stay in the files and are neutralised by `masks.json` at comparison time. They are not byte-reproducible, so there is no extractor test; the replay is the drift check.

- [ ] **Step 1: Record the goldens**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 -p tests.conformance.recorder --omlx-http-record=tests/conformance/goldens/http tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py -q 2>/dev/null | tail -2 && wc -l tests/conformance/goldens/http/*.jsonl`
Expected: `omlx-http-record: 261 exchanges`, `288 passed, 3 skipped`, and line counts 70 `test_api_auth.jsonl`, 183 `test_server_endpoints.jsonl`, 6 `test_server_queue_full_handler.jsonl`, 2 `test_sse_keepalive.jsonl` (261 total).

- [ ] **Step 2: Replay the goldens against the in-process app (E2)**

Run: `(cd native && CARGO_BUILD_JOBS=2 cargo build -p omlx-conform) && . /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 -p tests.conformance.recorder --omlx-http-replay=tests/conformance/goldens/http --omlx-conform=native/target/debug/omlx-conform tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py -q 2>/dev/null | grep -E "DIFF|omlx-http-replay|passed"`
Expected: no `DIFF` line, `omlx-http-replay: 261 exchanges, 0 differences` and `288 passed, 3 skipped` (about 50 s). If a `DIFF` line appears, the field it names is volatile only when two recordings of the same suite differ there; then add its pointer to the matching rule in `masks.json` and say so in the task report. Never add a non-volatile field.

- [ ] **Step 3: Write the failing tests**

In `tests/conformance/test_recorder.py`, replace the import block from `tests.conformance.recorder` with:

```python
from tests.conformance.recorder import (
    GOLDEN_DIR,
    OPENAPI_SNAPSHOT,
    REPO_ROOT,
    openapi_snapshot,
    serve_on_uds,
)
```

and append at the end of the file, after two blank lines:

```python
@needs_conform
def test_replay_of_the_committed_goldens_has_no_difference():
    result = replay(GOLDEN_DIR, "tests/test_sse_keepalive.py")
    assert result.returncode == 0, result.stdout
    assert "omlx-http-replay: 2 exchanges, 0 differences" in result.stdout


@needs_conform
def test_replay_reports_a_seeded_mutation(socket_dir):
    golden = (GOLDEN_DIR / "test_sse_keepalive.jsonl").read_text(encoding="utf-8")
    assert golden.count('\\"content\\":\\"Hi\\"') == 1
    (socket_dir / "test_sse_keepalive.jsonl").write_text(
        golden.replace('\\"content\\":\\"Hi\\"', '\\"content\\":\\"Ho\\"'),
        encoding="utf-8",
    )
    result = replay(socket_dir, "tests/test_sse_keepalive.py")
    assert result.returncode == 1, result.stdout
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert diffs == [
        "DIFF tests/test_sse_keepalive.py::TestStreamingRoutesShareKeepaliveIdentity"
        "::test_chat_completion_stream #0 POST /v1/chat/completions: stream event 2 "
        '(message): text at /choices/0/delta/content golden "Ho there" != actual "Hi there"'
    ]
    assert "omlx-http-replay: 2 exchanges, 1 differences" in result.stdout
```

- [ ] **Step 4: Run the tests to verify they fail without the goldens, then pass**

Run: `mv tests/conformance/goldens/http/test_sse_keepalive.jsonl /tmp/test_sse_keepalive.jsonl.aside && . /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_recorder.py -q 2>/dev/null | tail -1; mv /tmp/test_sse_keepalive.jsonl.aside tests/conformance/goldens/http/test_sse_keepalive.jsonl`
Expected: `2 failed, 6 passed` (the replay finds no recorded exchange; the mutation test cannot read the golden), then the golden is back in place.

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_recorder.py -q -rs`
Expected: `8 passed`, no `SKIPPED` line. `test_replay_reports_a_seeded_mutation` sees exactly the line `DIFF tests/test_sse_keepalive.py::TestStreamingRoutesShareKeepaliveIdentity::test_chat_completion_stream #0 POST /v1/chat/completions: stream event 2 (message): text at /choices/0/delta/content golden "Ho there" != actual "Hi there"`.

- [ ] **Step 5: Lint**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && ruff format --check tests/conformance/test_recorder.py && ruff check tests/conformance/test_recorder.py`
Expected: `1 file already formatted` and `All checks passed!`.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/test_recorder.py \
  tests/conformance/goldens/http/test_api_auth.jsonl \
  tests/conformance/goldens/http/test_server_endpoints.jsonl \
  tests/conformance/goldens/http/test_server_queue_full_handler.jsonl \
  tests/conformance/goldens/http/test_sse_keepalive.jsonl
git commit -F - <<'EOF'
test: record HTTP goldens of the front-door gate suites

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
EOF
```

### Task 10: Exit check (E2, E7)

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8, 9

**Files:**
- Create: `.superpowers/sdd/contracts-ewp/exit.md` (git-excluded; not committed)

**Interfaces:**
- Consumes: everything above, on the merged `claude/native-rewrite` branch: `omlx-conform` (`replay`, `ewp`, `ewp-fake`), the recorder plugin, `tests/conformance/goldens/http/`, `tests/test_ewp_host.py`, `tests/conformance/test_recorder.py`, `tests/conformance/test_tiny_model.py`.
- Produces: `exit.md` with the command, the exit code and the deciding output lines of every step below, and one verdict line per criterion (`E2: pass|fail`, `E7: pass|fail`).

Exit criteria (`.superpowers/tracks.md`, track B): E2 at library level (replaying the committed goldens against the in-process Python app served on a socket reports zero differences, and a seeded mutation is reported) and E7 (the EWP suite passes on the fake host and on `ewp_host.py` with the tiny model; text reassembled from EWP events equals the text of the direct `/v1/chat/completions` stream for the same greedy request). This task changes no tracked file. When a step fails, record it, do not fix code here; the failure goes back to the owning task.

- [ ] **Step 1: Rust crates are clean and their tests pass**

Run: `cd native && cargo fmt -p omlx-ewp -p omlx-conform --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-ewp -p omlx-conform --all-targets -- -D warnings && CARGO_BUILD_JOBS=2 cargo test -p omlx-ewp -p omlx-conform 2>&1 | grep "test result"; CARGO_BUILD_JOBS=2 cargo build -p omlx-conform`
Expected: no fmt output, clippy without warnings, and only `test result: ok.` lines: in cargo's order `0, 0, 2, 6, 4, 4, 5, 4, 0` for omlx-conform (lib, main, cli, compare, ewp_suite, golden, masks, replay, doc) and `0, 6, 8, 4, 3, 0` for omlx-ewp (lib, client, fake, schema, sse, doc).

- [ ] **Step 2: E7 on the fake host, through the binary**

Run:

```bash
D=$(mktemp -d /tmp/ewpexitXXXX) && mkfifo "$D/out"
native/target/debug/omlx-conform ewp-fake --uds "$D/fake.sock" > "$D/out" &
FAKE=$!
read -r READY < "$D/out" && echo "$READY"
native/target/debug/omlx-conform ewp --uds "$D/fake.sock" --model fake-llm --embedding-model fake-embed --rerank-model fake-rerank; echo "exit $?"
kill -TERM "$FAKE"; wait "$FAKE"; echo "fake exit $?"; ls "$D"
```

Expected: `listening <D>/fake.sock`, fourteen `ok` lines from `ok hello` to `ok rerank`, `ewp conformance: 14 passed, 0 skipped, 0 failed`, `exit 0`, `fake exit 0`, and `ls` shows only `out` (the socket was removed).

- [ ] **Step 3: E7 on `ewp_host.py` with the tiny model, and the Python units**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/test_ewp_host.py tests/conformance/test_tiny_model.py tests/conformance/test_recorder.py -q -rs 2>/dev/null | tail -3`
Expected: `37 passed` and no `SKIPPED` line. This includes `test_conformance_suite_passes_on_the_python_host` (`ewp conformance: 12 passed, 2 skipped, 0 failed`; the two skips are the embedding and rerank checks, which need models the tiny-model pool does not have) and `test_ewp_text_equals_the_public_chat_stream` (EWP text equals the `/v1/chat/completions` stream text, same finish reason, usage 6 and 16).

- [ ] **Step 4: E2, zero differences over the committed goldens**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 -p tests.conformance.recorder --omlx-http-replay=tests/conformance/goldens/http --omlx-conform=native/target/debug/omlx-conform tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py -q 2>/dev/null | grep -E "DIFF|omlx-http-replay|passed"; echo "exit ${PIPESTATUS[0]}"`
Expected: no `DIFF` line, `omlx-http-replay: 261 exchanges, 0 differences`, `288 passed, 3 skipped`, `exit 0`. If other tracks have changed the Python routes since Task 9, a difference here is a contract change and is recorded as such.

- [ ] **Step 5: E2, a seeded mutation is reported**

Run:

```bash
M=$(mktemp -d /tmp/e2mutXXXX) && cp tests/conformance/goldens/http/*.jsonl "$M/"
python3 - "$M/test_server_queue_full_handler.jsonl" <<'PY'
import json, sys
path = sys.argv[1]
records = [json.loads(line) for line in open(path, encoding="utf-8")]
records[0]["response"]["status"] = 500
open(path, "w", encoding="utf-8").write("".join(json.dumps(r, ensure_ascii=False, separators=(",", ":")) + "\n" for r in records))
PY
. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 -p tests.conformance.recorder --omlx-http-replay="$M" --omlx-conform=native/target/debug/omlx-conform tests/test_server_queue_full_handler.py -q 2>/dev/null | grep -E "DIFF|omlx-http-replay"; echo "exit ${PIPESTATUS[0]}"
```

Expected: exactly one line `DIFF tests/test_server_queue_full_handler.py::TestQueueFullHandler::test_api_route_uses_openai_error_body #0 GET /v1/raise: status: golden 500 != actual 503`, then `omlx-http-replay: 6 exchanges, 1 differences` and `exit 1`. (`test_replay_reports_a_seeded_mutation` in Step 3 covers a stream text mutation.)

- [ ] **Step 6: The public contract and the workspace state**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m tests.conformance.recorder 2>/dev/null | cmp - tests/conformance/goldens/http/openapi.json && echo snapshot-current; git status --short; git status --short native/Cargo.lock`
Expected: `snapshot-current`; `git status --short` lists at most ` M native/Cargo.lock` (the stale lock rewritten by cargo; record whether it is modified, do not commit it) and no other tracked or untracked file outside `.superpowers/`.

- [ ] **Step 7: Write the results**

Write `.superpowers/sdd/contracts-ewp/exit.md`: for Steps 1 to 6 the command, its exit code and the deciding lines; then `E2: pass` when Steps 4 and 5 matched, `E7: pass` when Steps 2 and 3 matched, otherwise `fail` with the step that failed; then the state of `native/Cargo.lock`. No commit.

---

## Self-review

**Spec coverage.** B2 (committed OpenAPI snapshot): Task 7, checked by `test_openapi_snapshot_is_current` and Task 10 Step 6. B4 (EWP v1 routes, events, ordering, one terminal event, `: ka`, fields only added): Task 1 (spec and schema), Tasks 2 and 3 (client, helpers, fake host), Task 8 (Python host), Task 5 (suite). R2 suites as the source of E2 goldens: Task 9. R3 (tiny random llama plus synthetic tokenizer, nothing downloaded): Task 6, used by Task 8. R8 (snapshot rebuilt here): Task 7. R10 (served under `/_engine/v1`, `include_in_schema=False`, only `omlx-conform` speaks EWP): Task 8 `test_config_apply_is_reserved_and_routes_stay_out_of_openapi`; mounting in worker mode is track F. Section 11 HTTP conformance (bytes after masking for unary bodies; concatenated deltas, ordered structural events, finish reason and usage for streams): Task 4. E2: Task 9 Steps 2 and 4, Task 10 Steps 4 and 5. E7: Task 5 (suite on the fake host), Task 8 (suite on `ewp_host.py` with the tiny model, text equality with `/v1/chat/completions`), Task 10 Steps 2 and 3. Embeddings and rerank fall out of existing pool calls and are included; `config/apply` is reserved (501) because it would need new engine code.

**Known limits, deliberate.** The fake host never idles long enough to send `: ka`; keep-alive comments are covered by the client test with hand-written frames (Task 2) and by `test_keepalive_comment_while_the_engine_is_silent` on the Python host (Task 8). The suite skips embeddings and rerank on the Python host because the tiny-model pool has no such models; the fake host runs both. HTTP goldens keep volatile values (ids, timestamps, two temporary paths in `test_api_auth.jsonl`) and rely on `masks.json`; they are not byte-reproducible, so the replay itself is their drift check.

**Placeholder scan.** No step says "TBD", "add appropriate handling" or similar; every created file is given in full, the two `Cargo.toml` edits and the Task 9 import change are exact.

**Type consistency.** Names used across tasks were checked against the code that ran: `EwpClient`, `EwpError::{Connect, Transport, Status, Decode, HostDied}`, `GenerationStream::next`, `FakeHost::{new, with_fault, router, wait_dropped}`, `Fault::NoTerminal`, `FAKE_LLM`/`FAKE_EMBED`/`FAKE_RERANK`, `Masks::{parse, select, header_rule}`, `compare::compare`, `replay::{Target, replay, Outcome}`, `ewp_suite::{run, summary, SuiteOptions, Verdict}`, `serve_on_uds`, `REPO_ROOT`, `GOLDEN_DIR`, `MASKS_FILE`, `create_ewp_router`, `build_tiny_model`, `MODEL_ID`. The plan was replayed task by task from a `git archive` of the `claude/native-rewrite` head: every command above produced the expected output quoted in its step.

**Proportion.** The plan is long because the execution model hands each task to an implementer who sees only that task, and every file it creates is given in full; the prose per task is limited to interfaces, behaviour the tests pin, and commands.
