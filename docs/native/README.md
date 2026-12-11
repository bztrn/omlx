# Native oMLX

oMLX is moving from Python to native code one layer at a time, behind differential tests against the Python
implementation, which stays the reference. The design is
[`docs/superpowers/specs/2026-12-10-native-rewrite-design.md`](../superpowers/specs/2026-12-10-native-rewrite-design.md);
this page says what is native today, how to build and switch it on, and how each claim is checked.

Everything below is verified on Linux x86_64 with MLX on the CPU. Metal builds, the macOS app with the native front
door, packaging and performance on Apple Silicon are not verified yet (design section 11).

## What is native today

| Part | Where | In the serving path |
|---|---|---|
| Front door: TCP and TLS listeners, streamed reverse proxy to the Python server over a Unix socket, WebSocket tunnel, peer-address headers, route-ownership table (every route owned by Python), supervision of the Python worker | `native/crates/omlx-server` | yes, when `server.front_door` is `native` |
| Engine Worker Protocol v1: specification, JSON schema, wire types, client, fake host | `docs/ewp/`, `native/crates/omlx-ewp` | the Python worker serves it under `/_engine/v1` on its socket; clients of the front door get 404 |
| Conformance tools: golden HTTP replay with a semantic stream comparator, the EWP suite, a fake EWP host | `native/crates/omlx-conform` | no (test tool) |
| `settings.json` load, validation and byte-identical save | `native/crates/omlx-config` | no |
| API key comparison, admin session tokens compatible with `itsdangerous` | `native/crates/omlx-auth` | no |
| Web UI shells (`login.html`, `dashboard.html`, `chat.html`) rendered with minijinja from the unchanged templates | `native/crates/omlx-web` | no |
| Thinking parser, tool-call parsers, tool-call stream filter | `native/crates/omlx-parse` | no |
| Engine spike: `omlx_engine.h` v0, a llama-type decoder with KV cache and batched decode on the MLX C++ API, safe Rust wrapper | `native/engine`, `native/crates/omlx-engine-sys`, `native/crates/omlx-engine` | no |

The Python server keeps answering every public route. With the native front door it runs as a worker behind
`omlx-server`: `omlx serve` execs `omlx-server`, which binds the public sockets, starts
`omlx serve --worker --uds <base>/run/pyhost-<port>.sock --supervisor-pid <pid>`, and accepts clients once the
worker answers `/health`. If either process ends, the other follows.

Not there yet: the EWP host fills in only the sampling values of `get_sampling_params` (temperature, top_p, top_k,
the repetition, presence and frequency penalties, min_p, max_tokens and the xtc values) and passes `stop` and
`seed` through. It does not apply the per-model thinking budget, the chat template arguments from the model
settings, the preserve-thinking default or `stop_skips_reasoning`, which the public routes apply; a caller of EWP
sends these itself or does without them. Only `omlx-conform` speaks EWP today.

## Build

```bash
make native                                   # release omlx-server, installed next to the Python interpreter
cd native && cargo build                      # every default crate; needs no MLX
```

`omlx serve` looks for `omlx-server` next to `sys.executable` first, then on `PATH`. The engine crates are not
default members because they build C++ against MLX; point CMake at the MLX of the Python environment:

```bash
export MLX_ROOT="$(python -c 'import mlx.core, pathlib; print(pathlib.Path(mlx.core.__file__).parent)')"
cd native && cargo build -p omlx-engine
```

## Switch the front door on

In the web UI: Settings, Advanced, "HTTP Front Door", choose "Native (omlx-server)", then restart the server. In
`~/.omlx/settings.json` (or `<base-path>/settings.json`) the same setting is:

```json
{"server": {"front_door": "native"}}
```

Set it back to `"python"` and restart to roll back. When `omlx-server` is not installed, or the worker socket path
would be too long, `omlx serve` prints a warning and runs the Python server as before.

## Exit gates

Run everything from the repository root in the Python environment that has `mlx` and the project's dependencies;
`make conformance` runs the Rust tests of the default crates and the Python conformance tests in one go. The tests
that start native binaries build them with `cargo build --locked` and skip only when `cargo` is missing; the
official-client check needs `node` 22.18 or newer (23.6 or newer on the 23 line, for its built-in TypeScript
support), `npm` and the npm registry, and skips with the reason when `node` is older.

The live gates (E2 live, E3, E7, the live-process checks and the official-client check) refuse to run while an
`omlx-server` installed by `make native` sits next to the Python interpreter, because `omlx serve` would run that
copy instead of the binary the tests just built; running `make native` again cannot help. Remove it first, and run
`make native` again afterwards if you want it installed:

```bash
rm "$(python -c 'import pathlib, sys; print(pathlib.Path(sys.executable).parent / "omlx-server")')"
```

| Gate | What it shows | Command |
|---|---|---|
| E1 | The four HTTP suites of design R2 pass through the front door as they pass directly (one documented exclusion) | `python -m pytest -p no:cacheprovider -n 0 -q tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py`, then the same with `-rx -p tests.conformance.via_front_door --front-door native/target/debug/omlx-server` |
| E2 | Recorded HTTP exchanges replay with zero differences after the declared masks: the committed goldens against the in-process app, and live exchanges of a real `omlx serve` replayed through the front door | `python -m pytest -p no:cacheprovider -n 0 -q -p tests.conformance.recorder --omlx-http-replay=tests/conformance/goldens/http --omlx-conform native/target/debug/omlx-conform tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py` and `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e2.py` |
| E3 | A client that closes a stream reaches the app as `http.disconnect` within 10 ms (median) of the direct server; `kill -9` of the front door ends the worker within 2 s | `cd native && cargo test -p omlx-server --test proxy closing_` and `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e3.py` |
| E4 | 36 web shell renders byte-identical to jinja2 | `cd native && cargo test -p omlx-web` |
| E5 | `settings.json` written by Rust is byte-identical to Python's for the inputs of `tests/test_settings.py` | `cd native && cargo test -p omlx-config` |
| E6 | Session tokens verify both ways between Rust and `itsdangerous`; expired and tampered tokens are refused | `cd native && cargo test -p omlx-auth` |
| E7 | The EWP suite passes on the fake host, on a test host and on the real worker behind the front door; EWP text equals the public chat stream | `python -m pytest -p no:cacheprovider -n 0 -q tests/test_ewp_host.py tests/conformance/test_integration_e7.py` |
| E8 | Every parser golden equal; at least 2,000 random chunkings per streaming corpus agree | `cd native && cargo test -p omlx-parse` |
| E9 | Greedy token ids for a staggered batch of 3 equal mlx-lm's `BatchGenerator` for 64 steps; logits within 1e-4; cache extract and restore; foreign-thread calls refused | `cmake -S native/engine -B native/engine/build/dev -G Ninja -DCMAKE_BUILD_TYPE=Debug && ninja -C native/engine/build/dev && ctest --test-dir native/engine/build/dev` and `cd native && cargo test -p omlx-engine-sys -p omlx-engine` (both with `MLX_ROOT` set as above) |

The integration checks of the whole first deliverable:

| Check | Command |
|---|---|
| EWP mounted only in worker mode | `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_worker_app.py tests/conformance/test_integration_live.py` |
| Every OpenAPI operation has an owner in the route table | `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_routes.py tests/test_front_door_routes.py` |
| The official `openai` and `@anthropic-ai/sdk` clients get the same answers through the front door (needs `node` 22.18 or newer, 23.6 on the 23 line; skipped with the reason on an older `node`) | `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_sdk.py` |

## Goldens

Goldens are recorded from the Python reference and committed under `tests/conformance/goldens/`. Each family has a
test that re-runs its extractor into a temporary directory and requires byte-identical output, so a golden cannot
drift from the reference silently. Regenerate a family only when the Python behaviour changed on purpose, from the
repository root:

| Family | Regenerate with | Pinned by |
|---|---|---|
| `unit/settings` | `python -m tests.conformance.extract.settings` | `tests/conformance/test_extract_settings.py` |
| `unit/session_tokens` | `python -m tests.conformance.extract.session_tokens` | `tests/conformance/test_extract_session_tokens.py` |
| `unit/web_shells` | `python -m tests.conformance.extract.web_shells` | `tests/conformance/test_extract_web_shells.py` |
| `unit/thinking` | `python -m tests.conformance.extract.thinking` | `tests/conformance/test_extract_thinking.py` |
| `unit/tool_calls` | `python -m tests.conformance.extract.tool_calls` | `tests/conformance/test_extract_tool_calls.py` |
| `unit/stream_filter` | `python -m tests.conformance.extract.stream_filter` | `tests/conformance/test_extract_stream_filter.py` |
| `unit/engine` (tiny random weights and mlx-lm outputs) | `python tests/conformance/extract/engine_oracle.py --out tests/conformance/goldens/unit/engine` | `tests/conformance/test_extract_engine_oracle.py` |
| `http/*.jsonl` | `python -m pytest -p no:cacheprovider -n 0 -q -p tests.conformance.recorder --omlx-http-record=tests/conformance/goldens/http tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py` | the E2 replay above |
| `http/openapi.json` | `python -m tests.conformance.recorder > tests/conformance/goldens/http/openapi.json` | `tests/conformance/test_recorder.py` |
| Route table `native/crates/omlx-server/src/route_table.rs` | `python -m tests.test_front_door_routes` | `tests/test_front_door_routes.py` |

The engine goldens include two tiny `model.safetensors` files; `.gitignore` excludes `*.safetensors` and lets these
two through. The live exchanges of E2 and the client checks are recorded at run time and never committed, because
generated text depends on the MLX device.
