# Front Door Implementation Plan
DRAFT - tasks being written

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put a native front door in front of the Python server: the `omlx-server` binary owns the client listeners and forwards every request over a Unix socket to the unchanged Python app running in worker mode, switched by the `server.front_door` setting, and proven by running the four HTTP test files of design R2 through it (exit criterion E1).

**Architecture:** `omlx-server` (crate `native/crates/omlx-server`) binds its TCP listeners first, starts the Python worker as a child with a lifeline pipe on its stdin, accepts only once the worker answers `GET /health`, and forwards each request on its own upstream HTTP/1.1 connection (hyper client over `tokio::net::UnixStream`) with streamed bodies, hop-by-hop header removal, WebSocket tunnelling and TLS termination; it replaces client-sent `x-omlx-peer`, `x-omlx-local`, `x-omlx-scheme` with the facts of the accepted connection and answers 404 for `/_engine/`. A route-ownership table (`Owner`, `RouteRule`, `RouteGroup`) lists every Python route, all owned by `Python`. On the Python side, `omlx serve` execs `omlx-server` when `server.front_door = "native"`, passing its own command line plus `--worker --uds <sock> --supervisor-pid <pid>`; worker mode serves on the socket through `PeerScopeMiddleware`, reports the supervisor pid in `/health`, signals it on restart, stores it in the GPU power marker, and exits on lifeline EOF. A pytest plugin (`tests/conformance/via_front_door.py`) reroutes every `TestClient` request through a real `omlx-server` process to the app served in-process by uvicorn on a Unix socket.

**Tech Stack:** Rust 1.97 (edition 2024, rust-version 1.90): tokio 1.54, hyper 1.13 (server and client `conn::http1`, upgrades), hyper-util 0.1 (`TokioIo`), http 1.6, http-body 1.1, http-body-util 0.1, pin-project-lite 0.2, percent-encoding 2.3, rustls 0.23 (ring) with tokio-rustls 0.26 and rustls-pki-types 1.16 (PEM parsing), nix 0.32 (signals), clap 4.6, tracing; dev: axum 0.8 (ws), tokio-tungstenite 0.30, rcgen 0.14, tempfile 3.27. Python 3.12.3 reference env: uvicorn 0.56.0, starlette 1.10.0 (its `TestClient` is built on `httpx2` 2.18.1), fastapi 0.166.0, pytest 9.1.1.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (sections 7, 8 B1 and B3, 10, 10.1 R2, R7, R10, 11; exit criterion E1, and the abort path of E3).

## Global Constraints

Repository and machine rules (from `.superpowers/tracks.md`), binding on every task:

- Machine: Linux x86_64, 4 cores. Rust 1.97, edition 2024; the workspace declares `rust-version = "1.90"`.
- Python reference env: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12.3). `omlx` is not installed in it: run Python from the worktree root so `import omlx` resolves to the worktree.
- Pytest: from the worktree root, `python -m pytest -p no:cacheprovider -n 0 <files>`.
- Cargo: from `<worktree>/native`, always with `CARGO_BUILD_JOBS=2` (other agents build at the same time). Commands below are written as `cd native && CARGO_BUILD_JOBS=2 cargo ...`.
- huggingface.co is blocked; never download a model. Do not probe other hosts. Use Context7 for crate APIs; versions are pinned in `native/Cargo.toml`.
- Apache-2.0 SPDX header (`// SPDX-License-Identifier: Apache-2.0` or `# SPDX-License-Identifier: Apache-2.0`) on every new source file.
- No TODO or FIXME, no commented-out code, no debug prints. Comments only for non-obvious invariants, one or two lines, ASCII punctuation. Doc comments and docstrings only on public items.
- Tests assert exact observable values. No sleep-based waits where an event can be awaited.
- Do not skip, loosen or delete Python tests. Do not reformat lines you did not change.
- No `OMLX_*` environment variable that switches behaviour; the switch is the setting `server.front_door` with its settings UI entry. Worker mode is selected by CLI flags (`--worker`, `--uds`, `--supervisor-pid`), never by environment.
- Port behaviour; write original code.
- `cargo fmt` clean and `cargo clippy --all-targets -- -D warnings` clean for `omlx-server`.
- No `unwrap()` or `expect()` outside tests and `main`. No `unsafe` except the one `nix::sys::signal::signal` call in `supervisor.rs` that restores the default disposition before re-raising the child's signal.
- New dependencies only from `[workspace.dependencies]`. This plan adds exactly one crate-level line, `percent-encoding.workspace = true` under `[dependencies]` of `omlx-server` (Task 1). Nothing is added to the root manifest.
- Commit trailer for every commit in this plan (append after a blank line):

```
Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
```

Owned paths (touch nothing else; `.superpowers/` is git-excluded scratch):

- `native/crates/omlx-server/**`, and the `native` target in `Makefile`
- `omlx/cli.py`, `omlx/worker/peer_scope.py`, and the minimal worker-mode edits in `omlx/server.py`, `omlx/admin/routes.py`, `omlx/utils/gpu_power.py`, `omlx/settings.py`
- The settings UI entry for `server.front_door`: `apps/omlx-web/omlx_web/templates/dashboard/_settings.html`, `apps/omlx-web/omlx_web/static/js/dashboard.js`, `apps/omlx-web/omlx_web/i18n/*.json`
- `tests/conformance/via_front_door.py`, `tests/test_worker_mode.py`, `tests/test_front_door_*.py`
- One line in `tests/test_settings.py` (`TestServerSettings.test_to_dict` gains the new key `"front_door": "python"`; Task 6). This extends the expected value of an exact-dict assertion that the new setting necessarily changes; nothing is loosened.
- Workspace for notes and exit results: `.superpowers/sdd/front-door/`

Existing state at the base commit `eb928ec`: `native/crates/omlx-server/` has `Cargo.toml` (deps: omlx-config, omlx-ewp, anyhow, bytes, clap, futures-util, http, http-body, http-body-util, hyper, hyper-util, libc, nix, pin-project-lite, rustls, rustls-pki-types, serde, serde_json, thiserror, tokio, tokio-rustls, tokio-util, tower, tracing, tracing-subscriber; dev-deps axum, rcgen, tempfile, tokio-tungstenite), `src/lib.rs` (SPDX line plus a doc comment) and `src/main.rs` (`fn main() {}`). `omlx/worker/__init__.py` exists. `tests/conformance/__init__.py` exists. `native/Cargo.lock` at the base commit is stale; the first cargo command rewrites it. Never `git add native/Cargo.lock`.

Chain: every task is in chain `front-door`, executed in order in one worktree, except the last task (chain `exit`), which runs after all tracks are merged. Tasks 1 to 5 are Rust, 6 and 7 are Python, Task 8 joins them (it needs the binary of Task 5 and the worker mode of Task 7).

## Review Focus

The five failure modes most likely to bite a person running the front door, each pinned by a test in the task that owns the code:

1. **A client forging its own address.** Any `x-omlx-peer`, `x-omlx-local`, `x-omlx-scheme` a client sends, in any letter case, or names in `Connection` to have it removed, must never reach Python; Python must see the front door's values. Tests: `headers::tests::client_sent_peer_headers_are_replaced`, `a_connection_header_cannot_remove_the_peer_headers` (Task 2), `peer_headers_describe_the_client_connection` (Task 3), `test_peer_headers_are_removed_from_the_scope` (Task 7).
2. **Reaching the engine protocol from outside.** `/_engine`, `/_engine/...` and percent-encoded spellings (`/%5Fengine/v1/x`, `/_%65ngine/v1/x`) must be 404 without touching the worker, while `/_engineering` still passes. Test: `engine_paths_are_not_reachable` (Task 3).
3. **A disconnect that the engine never hears about.** A client that closes mid-stream, or before the first byte of the answer, must close the upstream connection so uvicorn reports `http.disconnect` and the generation is aborted. Tests: `closing_the_client_mid_stream_closes_the_host_connection`, `closing_the_client_before_the_answer_closes_the_host_connection` (Task 3).
4. **An orphaned worker.** `kill -9` of the front door must end the worker (lifeline EOF), and a worker exit must end the front door with the same code or signal so the app's restart budget is unchanged. Tests: `the_host_reads_end_of_file_when_the_front_door_is_killed`, `the_exit_code_of_the_host_becomes_the_exit_code`, `a_signal_that_ends_the_host_ends_the_front_door_the_same_way` (Task 5), `test_lifeline_eof_exits_the_worker` (Task 7).
5. **A world-reachable worker socket.** The worker trusts the peer headers, so only this user may connect: `<base>/run` must be mode 0700 and the socket 0600, and a stale socket file from a crash must not block the bind. Tests: `test_front_door_command_creates_a_private_run_directory`, `test_worker_socket_is_private_and_replaces_a_stale_file` (Task 7).

---

## File Structure

| File | Responsibility |
|---|---|
| `native/crates/omlx-server/Cargo.toml` | adds `percent-encoding` |
| `native/crates/omlx-server/src/lib.rs` | module list |
| `native/crates/omlx-server/src/routes.rs` | `Owner`, `RouteGroup`, `RouteRule`, FastAPI path-template matching, `find`, `owner` |
| `native/crates/omlx-server/src/route_table.rs` | generated `BUILTIN` table, 161 rules, all `Owner::Python` |
| `native/crates/omlx-server/src/headers.rs` | peer-scope header names, hop-by-hop removal, upgrade detection, `prepare_request` |
| `native/crates/omlx-server/src/proxy.rs` | `Upstream` (Unix-socket HTTP/1.1 client, per-request connection tied to the response body, upgrade tunnel, `/health` probe), `json_error` |
| `native/crates/omlx-server/src/serve.rs` | `FrontDoor` (404 for `/_engine/`, owner dispatch), `bind`, `accept` |
| `native/crates/omlx-server/src/tls.rs` | `acceptor` from PEM certificate chain and key |
| `native/crates/omlx-server/src/supervisor.rs` | `Host` (spawn with lifeline stdin, own process group, signal), `healthy`, `exit_like` |
| `native/crates/omlx-server/src/main.rs` | CLI, bind before spawn, accept after health, signal forwarding, shared fate |
| `native/crates/omlx-server/tests/{common/mod.rs,proxy.rs,tunnel.rs,supervisor.rs}` | integration tests against an axum stand-in host on a Unix socket |
| `Makefile` | `native` target: release build and install next to the Python interpreter |
| `tests/test_front_door_routes.py` | pins `route_table.rs` to the routes of `omlx.server.app`; regenerates it when run as a script |
| `omlx/settings.py`, `omlx/admin/routes.py`, settings UI files | `server.front_door` (`python` default, `native`) |
| `omlx/server.py`, `omlx/utils/gpu_power.py`, `omlx/admin/routes.py` | supervisor pid in `/health`, restart signal and GPU power marker |
| `omlx/worker/peer_scope.py` | `PeerScopeMiddleware`, `WorkerConfig` |
| `omlx/cli.py` | `--worker`, `--uds`, `--supervisor-pid`, lifeline watcher, worker socket bind, `_front_door_command` and the exec |
| `tests/test_worker_mode.py` | Python worker-mode behaviour |
| `tests/conformance/via_front_door.py` | pytest plugin of R2 |
| `tests/test_front_door_plugin.py` | the plugin routes `TestClient` traffic through a real `omlx-server` |

## Tasks

| # | Title | Purpose |
|---|---|---|
| 1 | Route ownership table | `Owner`, `RouteRule`, `RouteGroup`, template matching and the generated 161-rule `BUILTIN` table pinned to the Python app by `tests/test_front_door_routes.py` |
| 2 | Peer-scope and hop-by-hop header rules | `headers.rs`: what crosses the hop to the worker, and that clients cannot forge the peer headers |
| 3 | Streamed Unix-socket reverse proxy | `proxy.rs` and `serve.rs`: per-request upstream connection, streamed bodies, abort on client close, 404 for `/_engine/`, 502 when the worker is absent |
| 4 | TLS termination and WebSocket tunnel | `tls.rs` with the Python server's PEM files; tunnel and TLS integration tests |
| 5 | Supervisor binary and `make native` | `supervisor.rs`, `main.rs`: bind before spawn, accept after `/health`, lifeline, signal forwarding, shared exit; `Makefile` target |
| 6 | `server.front_door` setting and supervisor pid | setting with validation, admin API and settings UI; `/health` pid, restart signal and GPU power marker use the supervisor pid |
| 7 | Python worker mode and the exec | `PeerScopeMiddleware`, `WorkerConfig`, `--worker`/`--uds`/`--supervisor-pid`, lifeline, private socket, `_front_door_command` and `execv` in `omlx serve` |
| 8 | Through-front-door pytest plugin | `tests/conformance/via_front_door.py` and its self-test against the built binary; the one documented exclusion |
| 9 | Exit check | E1 over the four R2 files, Rust and Python suites, a live `omlx serve` behind the native front door including `kill -9` |

