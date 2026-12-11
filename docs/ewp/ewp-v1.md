# Engine Worker Protocol v1

The Engine Worker Protocol (EWP) is how a front door or a conformance tool talks to an engine host. A host is
any process that owns models and runs them: the Python host (`omlx/worker/ewp_host.py` around the unchanged
`EnginePool`), the native engine, or the fake host in `omlx-ewp`. The protocol is language neutral so that a
third host can be added without changing its clients.

Every JSON message is defined in [`ewp-v1.schema.json`](ewp-v1.schema.json) (JSON Schema draft 2020-12). Validate
a message against the `$defs` entry named in this document. The Rust wire types are in
`native/crates/omlx-ewp/src/types.rs`; the conformance suite is `omlx-conform ewp`.

## Transport

- HTTP/1.1 on a Unix domain socket. The pyhost socket is `<base>/run/pyhost-<port>.sock`, where `<port>` is the
  public port, and the native engine socket is `<base>/run/engine.sock`; the directory has mode 0700, which is the
  only access control.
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
  `repetition_penalty`, `presence_penalty`, `frequency_penalty`, `stop`, `seed`. The server that mounts the host
  fills in an absent sampling value the way `get_sampling_params` does for the public API and the model:
  `temperature`, `top_p`, `top_k`, `repetition_penalty`, `presence_penalty`, `frequency_penalty`, `min_p`,
  `max_tokens`, `xtc_probability` and `xtc_threshold`; `stop` and `seed` pass through as sent. In v1 the host does
  not apply the other per-model steps of the public routes: the thinking budget, the chat template arguments from
  the model settings, the preserve-thinking default and `stop_skips_reasoning`. A client sends what it needs of
  these itself (chat template arguments in `input.chat_template_kwargs`) or does without them.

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
