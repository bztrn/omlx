# Native rewrite of the oMLX Python layers: design

Date: 2026-12-10. Branch: `claude/native-rewrite`. Base: upstream `a0d4cc78`.

## 1. Intent

Replace the Python layers of oMLX with native code, choosing per layer among C, Objective-C, C++, Rust, Go,
Node.js, TypeScript and Swift/SwiftUI, while the product stays usable at every step: the HTTP API, the `~/.omlx`
state, the CLI, the web UI, the Mac app and `brew services`.

Scale that the design has to respect: 394k Python lines in `omlx/`, 32k in `apps/`, 353k in `tests/`. 118k of it is
model-family graph code that follows upstream mlx-lm and mlx-vlm changes. The kernels are already 26k lines of C++,
Metal and Objective-C++, built as MLX `Primitive`s pinned to MLX 0.32.5.

## 2. Goals, non-goals, anti-goals

Goals
- Every phase ends in a working product, and a phase may be the last one.
- Each ownership change is one setting that can be flipped back.
- The Python implementation is the reference: native code is accepted only on differential evidence against it.
- Everything that can be verified on Linux x86_64 with MLX CPU is verified there; the rest is listed as an
  Apple Silicon backlog and never claimed as verified.

Non-goals
- Line-by-line translation of `scheduler.py`, `engine_pool.py` or the monkeypatch mechanism in `omlx/patches/`.
- Porting the long tail (section 9) before usage data asks for it.
- An upstream pull request. This is a fork. Upstream asks for a discussion before a change over 1,000 lines.

Anti-goals
- A big-bang cut-over whose first shippable state is months away.
- A second runtime added only for taste (no Go, no Node in the serving path).
- Dropping a capability silently.

## 3. Constraints that were measured

| Fact | Evidence |
|---|---|
| The reference suite runs on Linux with `mlx[cpu]==0.32.5` | 16,137 passed, 3,003 skipped, 756 failed, 45 errors; the run timed out at 99% |
| The seam exists today | Python server on a Unix socket behind a 65-line Rust proxy: `/v1/models` byte-identical, streamed chat equal in text, finish reason and usage, abort reached the engine 1 ms after client close |
| Proxy cost on Linux loopback | 1-token chat 18.59 ms direct, 18.76 ms proxied |
| The HTTP tests are reusable as a gate | 288 passed, 3 skipped for four HTTP test files; re-run by a judge |
| Public surface | 142 paths, 151 operations, 97 schemas; 114 operations under `/admin/api`; one WebSocket route |
| C++ on the MLX C++ API works here | clang 18 against the wheel's `mlx/include` and `libmlx.so` |
| No Swift toolchain, no Apple Silicon, no Metal in this environment | `download.swift.org` and `huggingface.co` are blocked by network policy |
| SSE delta boundaries are not stable between runs | stream comparison must be semantic, not byte-wise |

## 4. Approaches considered

Three complete proposals were written independently and scored by three judges (delivery risk, performance and
MLX integration, product and platform). Totals out of 150: strangler 133, rust-cpp 131, swift-first 86. All three
judges picked the strangler and asked for the rust-cpp engine boundary to be grafted into it.

1. **Strangler** (chosen base). A Rust front door takes the listening sockets and forwards to the unchanged Python
   server on a Unix socket. Ownership then moves by route group, wire dialect and model family. Inference moves
   last, behind one Engine Worker Protocol that Python implements first.
2. **Rust control plane with an in-process C++ engine**. Same end-state languages and the best hot path, but its
   first shipped phase replaces about 60k lines at once and rollback is the whole previous release.
3. **Swift-first on mlx-swift-lm**. Reuses an existing model zoo and shares types with the app, but nothing can be
   compiled here, mlx-swift vendors MLX 0.32.0 against the kernels' 0.32.5 pin, and it has no continuous batching.

## 5. Decisions

These were my calls; the request delegated the choice of languages and the execution.

| # | Decision | Reason |
|---|---|---|
| D1 | **Rust** for sockets, text, files and policy | The reference implementations the text side needs are Rust crates (`tokenizers`, `minijinja`, `jsonschema`, `safetensors`, `openai-harmony`), and Rust can sit next to C++ without a second runtime |
| D2 | **C++20 on the MLX C++ API** for tensors, linking the existing **Metal and Objective-C++** kernels | The kernels are MLX `Primitive`s that depend on MLX internals; no other language reaches them without a binding layer |
| D3 | **Swift/SwiftUI** stays the macOS app, unchanged until the last phase | Its contract with the server is argv, pid, env, signals and `/health`, all preserved |
| D4 | Web UI templates and Alpine JS stay; Rust renders the shells | No user-visible gain from a rewrite; byte parity is checkable |
| D5 | **TypeScript** only for an optional black-box conformance run with the official `openai` and `@anthropic-ai/sdk` clients | A consumer that does not share the server's serde types cannot hide a schema mistake |
| D6 | **C** only as the ABI between Rust and C++ (`omlx_engine.h`) | Small, versioned, no C++ types across the boundary |
| D7 | No Go, no Node.js in the serving path | Go would need cgo to the Rust crates and to C++; Node adds a runtime to the DMG |
| D8 | Python shrinks to an engine host (`pyhost`) and an offline toolbox | The long tail keeps working with no port |
| D9 | The engine boundary is the rust-cpp `omlx_engine.h`, not the strangler's `omlx_mlx.h` | In-memory cache payloads, grammar inside the decode step, status codes, thread affinity enforced on both sides |
| D10 | The native engine can be linked in-process behind the same `EngineHost` trait | Fallback if the Mac numbers for the socket hop miss the same-Mac performance rule |

## 6. Layer assignment

| Layer (Python LOC) | Target | Strategy |
|---|---|---|
| http-server (10k) | Rust: axum, tokio, hyper, hyper-util, tower-http, rustls | P1 transparent proxy and supervision; P3 native handlers and SSE writer |
| api-layer (21k) | Rust: serde, jsonschema, aho-corasick, minijinja, tokenizers | P3, flipped per route and dialect after shadow parity |
| admin (26k) | Rust handlers | P2 by route group; engine-coupled admin stays Python |
| models-settings (15k) | Rust: serde, atomic 0600 writes | P2; the MLX-touching half stays in each engine host |
| platform-services (25k) | Rust: reqwest, rusqlite | P2 downloads, logs, updates; P3 usage writer |
| web-ui (10k py, 22k templates, 21k JS) | templates and JS kept; Rust glue with minijinja | P1 shadow, P2 flip |
| mac-app (58k Swift) | Swift | no change until P6 |
| scheduler (19k) | new Rust policy + C++ batch decode for native families | Python scheduler stays for Python families and is the trace oracle |
| engines (29k) | Python host; Rust pool and guard for native families | EWP shim first, native pool in P4 |
| kv-cache (22k) | Rust index, hot tier, SSD writer; C++ tensor slicing | P4, own directory, numerics tag `native-1` |
| custom-kernels (9k py, 26k native) | C++/Metal/ObjC++ unchanged | built twice: nanobind for pyhost, static for the native engine |
| patches-core (36k), patches-models (118k) | C++ per family | generic decoder and a family kit; flagships one by one in P5 |
| prefill-speculative, quantization, cluster, cuda-helper | Python | stay; reasons in section 9 |
| tests | Python oracle stays; Rust harness added | `omlx-conform`, golden recorder, through-front-door plugin |

## 7. Process model

```
OMLX.app (Swift) --spawn--> python -m omlx.cli serve --base-path B --port P
                               | execv when settings.server.front_door = "native"
                               v
clients --TCP/TLS--> omlx-server (Rust, no MLX): listeners, route table, supervision
                        | HTTP/1.1 on B/run/pyhost.sock        | HTTP/1.1 on B/run/engine.sock (P4)
                        v                                      v
        pyhost = python -m omlx.cli serve --worker ...        omlx-engine (Rust + C++ on MLX)
```

- MLX runs only in pyhost and `omlx-engine`. A Metal fault cannot take down the listener.
- Cancellation: the client closes, hyper drops the response body, the upstream connection closes, and uvicorn
  reports `http.disconnect`. One upstream connection per in-flight stream.
- The front door binds the public socket before it starts pyhost and does not accept until pyhost answers
  `/health`.
- P1 and P2 share fate: if pyhost exits, the front door exits with the same code, so the app's restart budget
  behaves as today. Each child holds the read end of a lifeline pipe and exits on EOF.

## 8. Contracts

**B1 App and CLI to server (unchanged).** `python -m omlx.cli serve --base-path <b> --port <p>`. Three couplings make
the exec visible unless handled: `/health` reports `os.getpid()` (`omlx/server.py:3503`), restart sends SIGTERM to
itself (`omlx/admin/routes.py:4904-4938`), and the GPU power marker stores the owner pid
(`omlx/utils/gpu_power.py:33,284`). Worker mode takes `--supervisor-pid` for these. They are CLI flags, not
`OMLX_*` variables. The switch is the setting `server.front_door` with a settings UI entry.

**B2 Public HTTP (frozen).** The OpenAPI snapshot is committed and every phase is judged against it.

**B3 Front door to pyhost.** Streamed reverse proxy over a Unix socket in `<base>/run/` (mode 0700). Under a Unix
socket the ASGI scope has `client = null`, and Python makes security decisions from the peer address
(`omlx/admin/routes.py:2180-2185`, `omlx/admin/auth.py:268-279`, `388-394`). The front door strips `x-omlx-peer`,
`x-omlx-local` and `x-omlx-scheme` from client requests and sets them itself; worker mode installs a middleware
that restores `scope["client"]`, `scope["server"]` and `scope["scheme"]`. Ownership is a table:

```rust
pub enum Owner { Python, Shadow, Native }
pub struct RouteRule { pub method: Method, pub pattern: &'static str, pub group: RouteGroup, pub default: Owner }
```

**B4 Engine Worker Protocol v1.** HTTP/1.1, JSON and SSE on a Unix socket; language neutral so a third host can be
added later.

```
GET    /_engine/v1/hello               -> {"ewp":1,"host":"python|native","pid":..,"mlx":"0.32.5","families":[..]}
POST   /_engine/v1/generations         -> text/event-stream; events queued | loading | out | error; ": ka" when idle
DELETE /_engine/v1/generations/{id}    -> 204, idempotent
POST   /_engine/v1/prepare             -> rendered prompt and token count
POST   /_engine/v1/embeddings | /rerank
GET    /_engine/v1/memory              -> resident and reserved bytes, per-model rows
POST   /_engine/v1/models/{id}/evict
POST   /_engine/v1/config/apply
```

`out` carries a `RequestOutput` delta (`omlx/request.py:415-470`). Events are ordered; there is exactly one terminal
event; a stream that ends without one means the host died. Fields are only added within a major version. The
native engine emits one event per decode step for the whole batch.

**B5 Rust to C++ (`native/engine/include/omlx_engine.h`, C11).** Opaque handles; every function returns
`omlx_status` (`OMLX_OK`, `OMLX_UNSUPPORTED`, `OMLX_E_OOM`, `OMLX_E_CACHE_CORRUPT`, `OMLX_E_OVERFLOW`,
`OMLX_E_INVALID`, `OMLX_E_WRONG_THREAD`, `OMLX_E_INTERNAL`); no exception crosses; structs start with
`uint32_t struct_size`; the thread that loads an engine is its engine thread, checked in C++ at run time and by
`!Send` handles in Rust. One crossing per decode step. Surface: runtime init and memory, engine load, describe and
free, sequence new and free, prefill, batch insert, decode step, batch remove, cache extract and restore with
in-memory payloads, grammar compile, embed. Grammar matching, penalties and sampling run inside the decode step.

**B6 Memory between hosts.** Each host keeps a complete pool and guard. An arbiter in the front door reads both
`/memory` reports and posts each host's footprint to the other; pyhost adds it to the sum it already takes from
other processes (`omlx/engine_pool.py:2566`). One global load token: two hosts never load at the same time.

**B7 Files.** One writer per file per phase. Native KV blocks live in `<ssd_cache_dir>/native/` with numerics tag
`native-1`. Admin session cookies keep the `itsdangerous` format so sessions survive a flip and a rollback.

## 9. Phases

| Phase | Product after it | Exit evidence | Rollback |
|---|---|---|---|
| P0 Contracts and oracle | unchanged; EWP v1, golden recorder, `omlx-conform`, OpenAPI snapshot | EWP suite on a fake host and on pyhost | none needed |
| P1 Front door | `omlx-server` owns the listeners and forwards everything | HTTP suites pass through it; abort delay within 10 ms of direct | `server.front_door = python` |
| P2 Control plane | native shells, auth, settings, downloads, logs | unit goldens; byte-identical state files | per-group setting |
| P3 Protocol plane | native OpenAI, Anthropic and Responses routes over EWP | parser goldens over all tool-call dialects; engine-boundary shadow | per route and dialect |
| P4 Native engine v1 | `omlx-engine` serves plain-KV decoder families | greedy token parity with mlx-lm on CPU; batch conformance B=1 against B=3 | per-model `runtime = python` |
| P5 Families by demand | flagships, MTP, embeddings, rerank | P4 criteria per family | same |
| P6 Python optional | no CPython when all loaded models are native | clean Mac serves native families | reinstall the runtime |

Never ported unless usage data says otherwise: long-tail model graphs, cluster, the CUDA helper, oQ calibration,
audio engines and realtime voice, SpecPrefill, DFlash, ANE tuning, VLM-MTP, and the transformers and torch engines.
They cost one proxy rule and the continued presence of pyhost.

## 10. First deliverable (this branch)

Five tracks that are buildable and checkable on Linux. Each has its own plan under `docs/superpowers/plans/`.

| Track | Content | Exit criteria |
|---|---|---|
| A Front door | `omlx-server`: listener, Unix-socket upstream, streamed bodies, WebSocket tunnel, peer-scope headers, `/health` pid rewrite, lifeline supervision, route table. Python worker mode. Through-front-door pytest plugin | E1: the four HTTP files pass through the front door as they pass directly, at most 5 documented exclusions. E3: median close-to-abort delay within 10 ms of direct; `kill -9` of the front door ends pyhost within 2 s |
| B Contracts | Golden recorder, `omlx-conform` with the semantic stream comparator, EWP v1 spec, fake host, `ewp_host.py` | E2: recorded exchanges equal after masking declared volatile fields. E7: EWP suite passes on the fake host and on pyhost; reassembled text equals the direct chat stream |
| C Control-plane slices | settings load, validate and serialize; `itsdangerous`-compatible session tokens; web shells with minijinja | E4: shell renders byte-identical to jinja2. E5: byte-identical `settings.json` for the `tests/test_settings.py` inputs. E6: tokens verify both ways |
| D Protocol units | thinking parser, tool-call parsers, stream filter, as pure Rust against goldens taken from the Python functions | E8: every golden case equal; random chunkings of the stream filter show no divergence |
| E Engine spike | `omlx_engine.h` v0, a generic decoder and KV cache in C++ on the wheel's CPU `libmlx`, a Rust safe wrapper | E9: greedy token ids for a batch of 3 with staggered insert and remove equal mlx-lm's on tiny random weights; a foreign-thread call returns `OMLX_E_WRONG_THREAD` |

### 10.1 Scope rulings for the first deliverable

| # | Question | Ruling |
|---|---|---|
| R1 | Reference model for E9 | A plain-KV `llama`-type decoder with random weights generated locally. The oracle is the pinned mlx-lm (`mlx_lm.models.llama`, `BatchGenerator`). The six `prefill_contract` fixtures are hybrid or patched families and belong to P5 |
| R2 | The E1 gate | `tests/integration/test_server_endpoints.py`, `tests/test_sse_keepalive.py`, `tests/test_api_auth.py`, `tests/test_server_queue_full_handler.py`. The app under test stays inside the pytest process, served by uvicorn on a Unix socket from a thread, so monkeypatches and mocks still apply. Only the front door is a separate process |
| R3 | Model behind E2 and E7 | E2 goldens come from the existing HTTP suites with their mock engines. E7 uses a real MLX CPU model built locally: tiny random `llama` weights plus a synthetic tokenizer built with the `tokenizers` library and a chat template. Nothing is downloaded |
| R4 | Dialects in track D | `omlx/api/thinking.py`, and in `omlx/api/tool_calling.py` the parsers and `ToolCallStreamFilter`. Parsers under `omlx/patches/` and the ones mlx-lm and mlx-vlm own are out of scope; their results keep arriving in `RequestOutput.tool_calls` |
| R5 | Tokenizer inputs and recursive patterns in track D | Goldens are recorded at the function boundary; tokenizer-derived inputs are captured as data from the stub tokenizers the Python tests already use. Recursive patterns are written as scanners by hand. `fancy-regex` is allowed where a pattern needs look-around; PCRE2 is not |
| R6 | Content of `omlx_engine.h` v0 | Only what is implemented: runtime init and memory, engine load, describe and free, sequence new and free, prefill, batch insert, decode step, batch remove, cache extract and restore. Grammar and embed are declared when they are implemented, with an ABI version bump |
| R7 | Production switch in track A | In scope: `--worker`, `--uds`, `--supervisor-pid`, the peer-scope middleware, the `server.front_door` setting with its settings UI entry, and the exec in `omlx serve`. Worker mode itself reports the supervisor pid in `/health`, signals it on restart and stores it in the GPU power marker, so the proxy never rewrites a body. The binary is looked up next to `sys.executable`, then on `PATH`; when it is missing, `omlx serve` logs a warning and runs the Python server. `make native` builds it. Wheel, DMG and Homebrew packaging are Mac backlog |
| R8 | Earlier probes | They lived in a scratch directory and are not on this branch. The OpenAPI snapshot is rebuilt in track B and the proxy in track A |
| R9 | The shells in E4 | `login.html`, `dashboard.html` and `chat.html` in 12 languages. The comparison is at library level: the extractor records the context that `apps/omlx-web/omlx_web/routes.py` passes and the jinja2 output. The routes stay Python-owned |
| R10 | Where EWP is served | On the pyhost socket under `/_engine/v1`, mounted only in worker mode. The front door answers 404 for any client path under `/_engine/`. In this deliverable only `omlx-conform` speaks EWP |
| R11 | Reference environment | A Python 3.12 environment with `mlx[cpu]==0.32.5` and the pinned mlx-lm exists on the build machine. PyPI, crates.io, npm and public git are reachable; `huggingface.co` is not |

A sixth track, F, follows the merge of A to E: mount EWP in worker mode, run E1, E2, E3 and E7 against a real pyhost
with the tiny model, check that every operation in the OpenAPI snapshot has an owner in the route table, and drive
the official `openai` and `@anthropic-ai/sdk` clients through the front door.

## 11. Verification

- Unit goldens: Python functions are called in the reference environment and their inputs and outputs recorded as
  JSONL. Rust tests replay them and compare exact values.
- HTTP conformance: bytes for unary responses after masking declared volatile fields; for streams, concatenated
  deltas, ordered structural events, finish reason and usage.
- Through-the-proxy pytest: the existing HTTP tests are the gate for every route that is still Python.
- Engine: token-exact greedy parity on MLX CPU with the tiny fixtures in `tests/fixtures/prefill_contract/`.
- Apple Silicon backlog, nothing of which is verifiable here: Metal build and kernel parity, real-model parity per
  family, memory guard and arbiter on 16, 32 and 64 GB machines, the app with the exec'd front door, packaging,
  and performance numbers from `main` and from the change on the same Mac, model and settings.

## 12. Risks and open questions

1. Two engine stacks coexist from P4. Mixed-host eviction approximates the single pool.
2. The socket hop per decode step is measured only on Linux. If the Mac numbers are bad, D10 applies.
3. It is unknown whether two Metal processes trigger the GPU lockup that separate command queues trigger in one
   process. If they do, hosts need a cross-process GPU mutex or the engine moves in-process.
4. A 1 Hz arbiter between two memory guards may be too slow on 16 GB machines during concurrent loads.
5. Template parity through minijinja may never be complete for some models; those keep Python as authority.
6. The proxy is only as transparent as the tests can show. Three hidden couplings were found; there may be more.
7. Python and about 1 GB stay in the DMG until P6, and P6 may never be entered.
8. Whether the macOS MLX wheel ships headers and a relocatable library that a signed binary can load is unchecked.
