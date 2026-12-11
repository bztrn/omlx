# Front Door Implementation Plan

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
- New dependencies only from `[workspace.dependencies]`. This plan adds exactly one crate-level line, `percent-encoding.workspace = true` under `[dependencies]` of `omlx-server` (Task 3). Nothing is added to the root manifest.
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
- Cross-track, Task 6 only (tracks B and C are merged on this branch and record `ServerSettings`): the `front_door` field in `native/crates/omlx-config/src/{sections,validate}.rs` plus the new test `native/crates/omlx-config/tests/validate_front_door.rs`, the `en.json` key count in `native/crates/omlx-web/tests/locale_paths.rs`, and the goldens `tests/conformance/goldens/unit/{settings,web_shells}/**` and `tests/conformance/goldens/http/openapi.json`, which are regenerated by their own extractors, never edited by hand. Report these in the task report.
- Workspace for notes and exit results: `.superpowers/sdd/front-door/`

Existing state at the base commit `8762f70` (tracks B and C merged): `native/crates/omlx-server/` has `Cargo.toml` (deps: omlx-config, omlx-ewp, anyhow, bytes, clap, futures-util, http, http-body, http-body-util, hyper, hyper-util, libc, nix, pin-project-lite, rustls, rustls-pki-types, serde, serde_json, thiserror, tokio, tokio-rustls, tokio-util, tower, tracing, tracing-subscriber; dev-deps axum, rcgen, tempfile, tokio-tungstenite), `src/lib.rs` (SPDX line plus a doc comment) and `src/main.rs` (`fn main() {}`). `omlx/worker/__init__.py` and track B's `omlx/worker/ewp_host.py` exist (untouched here). `tests/conformance/__init__.py` exists. `native/Cargo.lock` is current at the base commit; Task 3's new `percent-encoding` dependency of `omlx-server` makes cargo rewrite it. Never `git add native/Cargo.lock` (the orchestrator refreshes it after merging).

Chain: every task is in chain `front-door`, executed in order in one worktree, except the last task (chain `exit`), which runs after all tracks are merged. Tasks 1 to 5 are Rust, 6 and 7 are Python, Task 8 joins them (it needs the binary of Task 5 and the worker mode of Task 7).

## Review Focus

The five failure modes most likely to bite a person running the front door, each pinned by a test in the task that owns the code:

1. **A client forging its own address.** Any `x-omlx-peer`, `x-omlx-local`, `x-omlx-scheme` a client sends, in any letter case, or names in `Connection` to have it removed, must never reach Python; Python must see the front door's values. Tests: `headers::tests::client_sent_peer_headers_are_replaced`, `a_connection_header_cannot_remove_the_peer_headers` (Task 2), `peer_headers_describe_the_client_connection` (Task 3), `test_peer_headers_are_removed_from_the_scope` (Task 7).
2. **Reaching the engine protocol from outside.** `/_engine`, `/_engine/...` and percent-encoded spellings (`/%5Fengine/v1/x`, `/_%65ngine/v1/x`) must be 404 without touching the worker, while `/_engineering` still passes. Test: `engine_paths_are_not_reachable` (Task 3).
3. **A disconnect that the engine never hears about.** A client that closes mid-stream, or before the first byte of the answer, must close the upstream connection so uvicorn reports `http.disconnect` and the generation is aborted. Tests: `closing_the_client_mid_stream_closes_the_host_connection`, `closing_the_client_before_the_answer_closes_the_host_connection` (Task 3).
4. **An orphaned worker.** `kill -9` of the front door must end the worker (lifeline EOF), and a worker exit must end the front door with the same code or signal so the app's restart budget is unchanged. Tests: `the_host_reads_end_of_file_when_the_front_door_is_killed`, `the_exit_code_of_the_host_becomes_the_exit_code`, `a_signal_that_ends_the_host_ends_the_front_door_the_same_way` (Task 5), `test_lifeline_eof_exits_the_worker` (Task 7).
5. **A world-reachable worker socket.** The worker trusts the peer headers, so only this user may connect: `<base>/run` must be mode 0700 and the socket 0600, and a stale socket file from a crash must not block the bind. Tests: `test_front_door_command_creates_a_private_run_directory`, `test_worker_socket_is_private_and_replaces_a_stale_file` (Task 7).

Merge notes for other tracks (not exercised by this plan's tests):

- Task 6 adds `server.front_door` to `ServerSettings`, so `settings.json` written by Python gains `"front_door": "python"` after `gpu_keep_warm_idle_window`. Task 6 therefore also teaches `omlx-config` the field and regenerates track C's settings and web-shell goldens and track B's OpenAPI snapshot; a track that merges after this one and touches `ServerSettings`, `en.json` or the public routes regenerates them again with the same extractors.
- Track F mounts EWP under `/_engine/v1` in worker mode; the front door already answers 404 for that prefix to clients, so only `omlx-conform` reaches it, over the socket.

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
| `native/crates/omlx-config/src/{sections,validate}.rs`, `native/crates/omlx-config/tests/validate_front_door.rs` | Rust mirror of `ServerSettings.front_door` (cross-track, Task 6) |
| `native/crates/omlx-web/tests/locale_paths.rs`, `tests/conformance/goldens/{unit/settings,unit/web_shells,http/openapi.json}` | `en.json` key count and regenerated goldens (cross-track, Task 6) |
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
| 6 | `server.front_door` setting and supervisor pid | setting with validation, admin API and settings UI; `/health` pid, restart signal and GPU power marker use the supervisor pid; the `omlx-config` mirror and regenerated goldens of the merged tracks B and C |
| 7 | Python worker mode and the exec | `PeerScopeMiddleware`, `WorkerConfig`, `--worker`/`--uds`/`--supervisor-pid`, lifeline, private socket, `_front_door_command` and `execv` in `omlx serve` |
| 8 | Through-front-door pytest plugin | `tests/conformance/via_front_door.py` and its self-test against the built binary; the one documented exclusion |
| 9 | Exit check | E1 over the four R2 files, Rust and Python suites, a live `omlx serve` behind the native front door including `kill -9` |

### Task 1: Route ownership table

**Model:** sonnet
**Chain:** front-door
**Depends on:** none

Design B3 makes ownership a table: every public route has a `RouteRule` with a default `Owner`. In this deliverable every rule is `Owner::Python`; later phases flip groups. The table is generated from the live FastAPI app so it cannot drift: a pytest asserts the committed file equals the rendering of `omlx.server.app.routes`, in Starlette's match order (first match wins). The rendering runs in a fresh interpreter (`python -m tests.test_front_door_routes --print`) because other tests register extra routers on the shared `app` object, which made an in-process comparison fail in a full-suite run. Paths without a rule (the opt-in cluster routers, 404s) also go to Python.

**Files:**
- Create: `tests/test_front_door_routes.py` (pins and regenerates the table)
- Create: `native/crates/omlx-server/src/routes.rs`
- Create (generated): `native/crates/omlx-server/src/route_table.rs`
- Modify: `native/crates/omlx-server/src/lib.rs`

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces (used by Tasks 3 and 5):
  - `pub enum Owner { Python, Shadow, Native }` (`Clone, Copy, Debug, PartialEq, Eq`)
  - `pub enum RouteGroup { Docs, Health, Models, Chat, Completions, Messages, Responses, Embeddings, Rerank, Decisions, Tokenize, Mcp, WebSearch, Audio, WebUi, AdminAuth, AdminModels, AdminSettings, AdminLogs, AdminCache, AdminDownloads, AdminBench, AdminQuant }`
  - `pub struct RouteRule { pub method: http::Method, pub pattern: &'static str, pub group: RouteGroup, pub default: Owner }`
  - `pub fn pattern_matches(pattern: &str, path: &str) -> bool`
  - `pub fn find<'a>(rules: &'a [RouteRule], method: &Method, path: &str) -> Option<&'a RouteRule>`
  - `pub fn owner(rules: &[RouteRule], method: &Method, path: &str) -> Owner`
  - `pub use crate::route_table::BUILTIN;` (`pub static BUILTIN: &[RouteRule]`, 161 rules)
  - all in `omlx_server::routes`.

- [ ] **Step 1: Write the Python test that pins the table**

Create `tests/test_front_door_routes.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The front door's route table lists every route the Python app serves.

Regenerate the table from the repository root with
``PYTHONPATH=apps/omlx-web python -m tests.test_front_door_routes``.
"""

import importlib.util
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest
from fastapi.routing import _IncludedRouter
from starlette.routing import Route, WebSocketRoute

ROOT = Path(__file__).resolve().parents[1]
TABLE = ROOT / "native/crates/omlx-server/src/route_table.rs"

# First matching prefix wins.
GROUPS = (
    ("/openapi.json", "Docs"),
    ("/docs", "Docs"),
    ("/redoc", "Docs"),
    ("/health", "Health"),
    ("/api/status", "Health"),
    ("/v1/models", "Models"),
    ("/v1/chat/completions", "Chat"),
    ("/v1/completions", "Completions"),
    ("/v1/messages", "Messages"),
    ("/v1/responses", "Responses"),
    ("/v1/embeddings", "Embeddings"),
    ("/v1/rerank", "Rerank"),
    ("/v1/systemone", "Decisions"),
    ("/v1/decisions", "Decisions"),
    ("/v1/tokenize", "Tokenize"),
    ("/v1/detokenize", "Tokenize"),
    ("/tokenize", "Tokenize"),
    ("/detokenize", "Tokenize"),
    ("/v1/mcp/", "Mcp"),
    ("/v1/web/", "WebSearch"),
    ("/v1/audio/", "Audio"),
    ("/v1/realtime", "Audio"),
    ("/admin/api/login", "AdminAuth"),
    ("/admin/api/setup-api-key", "AdminAuth"),
    ("/admin/api/auth/", "AdminAuth"),
    ("/admin/api/logout", "AdminAuth"),
    ("/admin/api/sub-keys", "AdminAuth"),
    ("/admin/auto-login", "AdminAuth"),
    ("/admin/api/models", "AdminModels"),
    ("/admin/api/reload", "AdminModels"),
    ("/admin/api/profile-", "AdminModels"),
    ("/admin/api/presets/", "AdminModels"),
    ("/admin/api/grammar/", "AdminModels"),
    ("/admin/api/hf/", "AdminDownloads"),
    ("/admin/api/ms/", "AdminDownloads"),
    ("/admin/api/logs", "AdminLogs"),
    ("/admin/api/usage", "AdminLogs"),
    ("/admin/api/stats", "AdminLogs"),
    ("/admin/api/activity", "AdminLogs"),
    ("/admin/api/ssd-cache/", "AdminCache"),
    ("/admin/api/hot-cache/", "AdminCache"),
    ("/admin/api/cache/", "AdminCache"),
    ("/admin/api/bench/", "AdminBench"),
    ("/admin/api/oq/", "AdminQuant"),
    ("/admin/api/upload/", "AdminQuant"),
    ("/admin/api/", "AdminSettings"),
    ("/admin", "WebUi"),
)

HEADER = """\
// SPDX-License-Identifier: Apache-2.0
//! Generated by `python -m tests.test_front_door_routes`; that test pins it to the Python app.

use http::Method;

use crate::routes::{Owner, RouteGroup as G, RouteRule};

const fn r(method: Method, pattern: &'static str, group: G) -> RouteRule {
    RouteRule {
        method,
        pattern,
        group,
        default: Owner::Python,
    }
}

/// Every route of `omlx.server.app`, in the order Python matches them.
#[rustfmt::skip]
pub static BUILTIN: &[RouteRule] = &[
"""
RULE = re.compile(r'^    r\(Method::([A-Z]+), "([^"]+)", G::(\w+)\),$', re.M)


def _walk(routes):
    for route in routes:
        if isinstance(route, _IncludedRouter):
            for candidate in route.effective_candidates():
                if isinstance(candidate, _IncludedRouter):
                    yield from _walk([candidate])
                else:
                    yield candidate.starlette_route or candidate.original_route
        else:
            yield route


def python_routes() -> list[tuple[str, str, str]]:
    """(method, path template, group) for every route of the Python app."""
    from omlx.server import app

    rows = []
    for route in _walk(app.routes):
        if isinstance(route, WebSocketRoute):
            methods = ["GET"]
        elif isinstance(route, Route):
            methods = sorted(route.methods)
        else:
            raise AssertionError(f"route kind without a rule: {route!r}")
        group = next(g for prefix, g in GROUPS if route.path.startswith(prefix))
        rows.extend((method, route.path, group) for method in methods)
    return rows


def render(rows) -> str:
    body = "".join(
        f'    r(Method::{method}, "{path}", G::{group}),\n'
        for method, path, group in rows
    )
    return f"{HEADER}{body}];\n"


def rendered_in_a_fresh_process() -> str:
    """render(python_routes()) for a newly imported app.

    Other tests register extra routers on the shared app object, so the
    table is compared with an app no test has touched.
    """
    path = os.pathsep.join(
        filter(None, ["apps/omlx-web", os.environ.get("PYTHONPATH")])
    )
    return subprocess.run(
        [sys.executable, "-m", "tests.test_front_door_routes", "--print"],
        cwd=ROOT,
        env={**os.environ, "PYTHONPATH": path},
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def test_every_python_route_has_a_rule():
    table = set(RULE.findall(TABLE.read_text()))
    assert set(RULE.findall(rendered_in_a_fresh_process())) <= table


@pytest.mark.skipif(
    importlib.util.find_spec("mlx_audio") is None
    or importlib.util.find_spec("omlx_web") is None,
    reason="the table also lists the optional audio and web UI routes",
)
def test_table_is_the_rendered_python_routes():
    assert TABLE.read_text() == rendered_in_a_fresh_process()


if __name__ == "__main__":
    if sys.argv[1:] == ["--print"]:
        sys.stdout.write(render(python_routes()))
    else:
        TABLE.write_text(render(python_routes()))
```

- [ ] **Step 2: Run it to verify it fails**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_routes.py -q`
Expected: 2 failed, each with `FileNotFoundError: [Errno 2] No such file or directory: '.../native/crates/omlx-server/src/route_table.rs'`.

- [ ] **Step 3: Write the route types, matcher and unit tests**

Create `native/crates/omlx-server/src/routes.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Route ownership: which implementation answers a request.

use http::Method;

pub use crate::route_table::BUILTIN;

/// The implementation that answers a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The Python engine host answers.
    Python,
    /// Python answers; the native handler runs beside it for comparison.
    Shadow,
    /// The front door answers.
    Native,
}

/// Routes that change owner together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteGroup {
    Docs,
    Health,
    Models,
    Chat,
    Completions,
    Messages,
    Responses,
    Embeddings,
    Rerank,
    Decisions,
    Tokenize,
    Mcp,
    WebSearch,
    Audio,
    WebUi,
    AdminAuth,
    AdminModels,
    AdminSettings,
    AdminLogs,
    AdminCache,
    AdminDownloads,
    AdminBench,
    AdminQuant,
}

/// One route of the public surface and its owner.
#[derive(Clone, Debug)]
pub struct RouteRule {
    pub method: Method,
    /// A FastAPI path template: `{name}` is one segment, `{name:path}` the rest of the path.
    pub pattern: &'static str,
    pub group: RouteGroup,
    pub default: Owner,
}

/// Whether `path` (already percent-decoded) matches the FastAPI path template `pattern`.
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let mut rest = path;
    let mut template = pattern;
    loop {
        let Some(open) = template.find('{') else {
            return rest == template;
        };
        let Some(after_literal) = rest.strip_prefix(&template[..open]) else {
            return false;
        };
        let Some(close) = template[open..].find('}') else {
            return false;
        };
        let name = &template[open + 1..open + close];
        template = &template[open + close + 1..];
        if name.ends_with(":path") {
            // Starlette's path converter is `.*`: with a literal tail the last occurrence wins.
            return match template {
                "" => true,
                tail => after_literal.ends_with(tail),
            };
        }
        let end = after_literal.find('/').unwrap_or(after_literal.len());
        if end == 0 {
            return false;
        }
        rest = &after_literal[end..];
    }
}

/// The first rule that matches, in table order, as Starlette resolves routes.
pub fn find<'a>(rules: &'a [RouteRule], method: &Method, path: &str) -> Option<&'a RouteRule> {
    rules
        .iter()
        .find(|rule| rule.method == *method && pattern_matches(rule.pattern, path))
}

/// The owner of a request. A path without a rule belongs to Python, which also
/// serves the opt-in cluster routers and answers 404 and 405 itself.
pub fn owner(rules: &[RouteRule], method: &Method, path: &str) -> Owner {
    find(rules, method, path).map_or(Owner::Python, |rule| rule.default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_table_lists_the_python_surface() {
        assert_eq!(BUILTIN.len(), 161);
        assert!(BUILTIN.iter().all(|rule| rule.default == Owner::Python));
    }

    #[test]
    fn literal_and_parameter_segments() {
        assert!(pattern_matches("/health", "/health"));
        assert!(!pattern_matches("/health", "/health/"));
        assert!(pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/resp_1"
        ));
        assert!(!pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/"
        ));
        assert!(!pattern_matches(
            "/v1/responses/{response_id}",
            "/v1/responses/a/b"
        ));
        assert!(pattern_matches(
            "/admin/api/models/{model_id}/profiles/{name}/apply",
            "/admin/api/models/m/profiles/p/apply"
        ));
    }

    #[test]
    fn path_parameters_take_slashes_and_may_be_empty() {
        assert!(pattern_matches(
            "/v1/models/{model_id:path}",
            "/v1/models/org/name"
        ));
        assert!(pattern_matches(
            "/admin/static/{path:path}",
            "/admin/static/"
        ));
        assert!(!pattern_matches(
            "/admin/static/{path:path}",
            "/admin/static"
        ));
    }

    #[test]
    fn first_match_wins_and_method_must_match() {
        let status = find(BUILTIN, &Method::GET, "/v1/models/status");
        assert_eq!(status.map(|rule| rule.pattern), Some("/v1/models/status"));
        let load = find(BUILTIN, &Method::POST, "/v1/models/org/load");
        assert_eq!(
            load.map(|rule| rule.pattern),
            Some("/v1/models/{model_id}/load")
        );
        let realtime = find(BUILTIN, &Method::GET, "/v1/realtime");
        assert_eq!(realtime.map(|rule| rule.group), Some(RouteGroup::Audio));
        assert!(find(BUILTIN, &Method::PUT, "/health").is_none());
    }

    #[test]
    fn a_path_without_a_rule_belongs_to_python() {
        assert_eq!(
            owner(BUILTIN, &Method::GET, "/api/cluster/node_id"),
            Owner::Python
        );
        let native = [RouteRule {
            method: Method::GET,
            pattern: "/health",
            group: RouteGroup::Health,
            default: Owner::Native,
        }];
        assert_eq!(owner(&native, &Method::GET, "/health"), Owner::Native);
        assert_eq!(owner(&native, &Method::GET, "/other"), Owner::Python);
    }
}
```

Replace `native/crates/omlx-server/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Front door for oMLX: listeners, route ownership, reverse proxy to engine hosts and host supervision.

mod route_table;
pub mod routes;
```

Matching rules the tests pin: `{name}` matches one non-empty segment; `{name:path}` matches the rest of the path including slashes and may be empty (Starlette's `path` converter is `.*`); everything else is literal; a trailing slash is significant.

- [ ] **Step 4: Generate the table**

Run from the worktree root (the web UI package must be importable so its five `/admin` page routes are listed):

```bash
PYTHONPATH=apps/omlx-web python -m tests.test_front_door_routes
wc -l native/crates/omlx-server/src/route_table.rs
grep -c '^    r(Method::' native/crates/omlx-server/src/route_table.rs
sha256sum native/crates/omlx-server/src/route_table.rs
```

Expected: `181`, `161`, and `885d8a756c219741dd8dfb659f40e2ad160c34da321b7a04dc4ce7d15c858d59`. The file starts with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Generated by `python -m tests.test_front_door_routes`; that test pins it to the Python app.

use http::Method;

use crate::routes::{Owner, RouteGroup as G, RouteRule};
```

and its first rules are `r(Method::GET, "/openapi.json", G::Docs)`, `r(Method::HEAD, "/openapi.json", G::Docs)`. If the hash differs, the Python app on this branch has different routes than at `8762f70`; then the line count and rule count differ too and the `builtin_table_lists_the_python_surface` assertion `161` must be changed to the new count. Do not edit the generated file by hand.

- [ ] **Step 5: Run both test suites**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_routes.py -q`
Expected: `2 passed`.

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --lib`
Expected: `test result: ok. 5 passed; 0 failed`.

- [ ] **Step 6: Lint**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 7: Commit**

```bash
git add tests/test_front_door_routes.py native/crates/omlx-server/src/lib.rs native/crates/omlx-server/src/routes.rs native/crates/omlx-server/src/route_table.rs
git commit -m "feat: add front door route ownership table

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 2: Peer-scope and hop-by-hop header rules

**Model:** sonnet
**Chain:** front-door
**Depends on:** 1

Behind a Unix socket the ASGI scope has `client = None`, and Python decides security questions from the peer address (design B3). The front door therefore removes every client-sent `x-omlx-peer`, `x-omlx-local` and `x-omlx-scheme` and sets them from the accepted connection. It also removes the hop-by-hop headers of RFC 9110 section 7.6.1 (the fixed set plus any header named in `Connection`), except that an upgrade request keeps `Connection: upgrade` and its `Upgrade` header so a WebSocket handshake can pass. The peer headers are inserted after the `Connection`-named removal, so a client cannot use `Connection: x-omlx-peer` to drop them.

**Files:**
- Create: `native/crates/omlx-server/src/headers.rs` (code and unit tests)
- Modify: `native/crates/omlx-server/src/lib.rs`

**Interfaces:**
- Consumes: nothing.
- Produces (used by Tasks 3 and 5), in `omlx_server::headers`:
  - `pub const PEER: HeaderName` (`x-omlx-peer`), `pub const LOCAL: HeaderName` (`x-omlx-local`), `pub const SCHEME: HeaderName` (`x-omlx-scheme`)
  - `pub enum Scheme { Http, Https }` with `pub fn as_str(self) -> &'static str` (`"http"`, `"https"`)
  - `pub struct PeerInfo { pub peer: SocketAddr, pub local: SocketAddr, pub scheme: Scheme }` (`Clone, Copy, Debug`)
  - `pub fn is_upgrade(headers: &HeaderMap) -> bool`
  - `pub fn strip_hop_by_hop(headers: &mut HeaderMap)`
  - `pub fn prepare_request(headers: &mut HeaderMap, info: &PeerInfo)`
  - Wire format: addresses as `SocketAddr` display (`192.0.2.7:51000`, `[::1]:8000`), scheme as `http`/`https`. Task 7's Python middleware parses exactly this.

- [ ] **Step 1: Write the module with its unit tests**

The `#[cfg(test)] mod tests` block at the end of the file is the test step; the tests must be present verbatim.

Create `native/crates/omlx-server/src/headers.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Header rules of the hop between a client and an engine host.

use std::net::SocketAddr;

use http::header::{CONNECTION, HeaderMap, HeaderName, HeaderValue, UPGRADE};

/// The peer address of the client connection, as `ip:port`.
pub const PEER: HeaderName = HeaderName::from_static("x-omlx-peer");
/// The local address the client connected to, as `ip:port`.
pub const LOCAL: HeaderName = HeaderName::from_static("x-omlx-local");
/// `http` or `https`, as the client connection was accepted.
pub const SCHEME: HeaderName = HeaderName::from_static("x-omlx-scheme");

const HOP_BY_HOP: [HeaderName; 9] = [
    CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-authenticate"),
    HeaderName::from_static("proxy-authorization"),
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("te"),
    HeaderName::from_static("trailer"),
    HeaderName::from_static("transfer-encoding"),
    UPGRADE,
];

/// How a client connection was accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

/// What the engine host needs to know about a client connection.
#[derive(Clone, Copy, Debug)]
pub struct PeerInfo {
    pub peer: SocketAddr,
    pub local: SocketAddr,
    pub scheme: Scheme,
}

/// Whether the message asks to switch protocols (`Connection: upgrade` with an `Upgrade` header).
pub fn is_upgrade(headers: &HeaderMap) -> bool {
    headers.contains_key(UPGRADE)
        && connection_tokens(headers).any(|token| token.eq_ignore_ascii_case("upgrade"))
}

fn connection_tokens(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
}

/// Remove the headers that belong to one connection: the fixed set and those `Connection` names.
pub fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = connection_tokens(headers)
        .filter_map(|token| HeaderName::from_bytes(token.as_bytes()).ok())
        .collect();
    for name in named.iter().chain(HOP_BY_HOP.iter()) {
        headers.remove(name);
    }
}

/// Rewrite request headers for the engine host. Client-sent peer headers never pass.
pub fn prepare_request(headers: &mut HeaderMap, info: &PeerInfo) {
    let upgrade = is_upgrade(headers)
        .then(|| headers.get(UPGRADE).cloned())
        .flatten();
    strip_hop_by_hop(headers);
    if let Some(protocol) = upgrade {
        headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(UPGRADE, protocol);
    }
    insert_address(headers, PEER, info.peer);
    insert_address(headers, LOCAL, info.local);
    headers.insert(SCHEME, HeaderValue::from_static(info.scheme.as_str()));
}

fn insert_address(headers: &mut HeaderMap, name: HeaderName, address: SocketAddr) {
    // A socket address prints as visible ASCII, so the conversion holds.
    if let Ok(value) = HeaderValue::from_str(&address.to_string()) {
        headers.insert(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> PeerInfo {
        PeerInfo {
            peer: "192.0.2.7:51000".parse().unwrap(),
            local: "[::1]:8000".parse().unwrap(),
            scheme: Scheme::Https,
        }
    }

    fn map(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        headers
    }

    fn sorted(headers: &HeaderMap) -> Vec<(String, String)> {
        let mut pairs: Vec<_> = headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect();
        pairs.sort();
        pairs
    }

    #[test]
    fn client_sent_peer_headers_are_replaced() {
        let mut headers = map(&[
            ("host", "example.test"),
            ("x-omlx-peer", "127.0.0.1:1"),
            ("X-Omlx-Peer", "127.0.0.1:2"),
            ("x-omlx-local", "127.0.0.1:3"),
            ("x-omlx-scheme", "http"),
        ]);
        prepare_request(&mut headers, &info());
        assert_eq!(
            sorted(&headers),
            [
                ("host".to_owned(), "example.test".to_owned()),
                ("x-omlx-local".to_owned(), "[::1]:8000".to_owned()),
                ("x-omlx-peer".to_owned(), "192.0.2.7:51000".to_owned()),
                ("x-omlx-scheme".to_owned(), "https".to_owned()),
            ]
        );
    }

    #[test]
    fn a_connection_header_cannot_remove_the_peer_headers() {
        let mut headers = map(&[
            ("connection", "x-omlx-peer, x-omlx-scheme, x-drop"),
            ("x-drop", "1"),
        ]);
        prepare_request(&mut headers, &info());
        assert_eq!(headers.get(PEER).unwrap(), "192.0.2.7:51000");
        assert_eq!(headers.get(SCHEME).unwrap(), "https");
        assert!(!headers.contains_key("x-drop"));
        assert!(!headers.contains_key(CONNECTION));
    }

    #[test]
    fn hop_by_hop_headers_do_not_pass() {
        let mut headers = map(&[
            ("connection", "keep-alive"),
            ("keep-alive", "timeout=5"),
            ("proxy-authorization", "Basic eA=="),
            ("proxy-connection", "keep-alive"),
            ("te", "trailers"),
            ("trailer", "x-checksum"),
            ("transfer-encoding", "chunked"),
            ("upgrade", "h2c"),
            ("content-type", "application/json"),
        ]);
        strip_hop_by_hop(&mut headers);
        assert_eq!(
            sorted(&headers),
            [("content-type".to_owned(), "application/json".to_owned())]
        );
    }

    #[test]
    fn an_upgrade_request_keeps_its_upgrade_headers() {
        let mut headers = map(&[
            ("connection", "keep-alive, Upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ]);
        assert!(is_upgrade(&headers));
        prepare_request(&mut headers, &info());
        assert_eq!(headers.get(CONNECTION).unwrap(), "upgrade");
        assert_eq!(headers.get(UPGRADE).unwrap(), "websocket");
        assert_eq!(
            headers.get("sec-websocket-key").unwrap(),
            "dGhlIHNhbXBsZSBub25jZQ=="
        );
    }

    #[test]
    fn an_upgrade_header_without_the_connection_token_is_not_an_upgrade() {
        assert!(!is_upgrade(&map(&[("upgrade", "websocket")])));
        assert!(!is_upgrade(&map(&[("connection", "upgrade")])));
    }
}
```

Replace `native/crates/omlx-server/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Front door for oMLX: listeners, route ownership, reverse proxy to engine hosts and host supervision.

pub mod headers;
mod route_table;
pub mod routes;
```

- [ ] **Step 2: Run the tests**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --lib headers`
Expected: `test result: ok. 5 passed; 0 failed` (`client_sent_peer_headers_are_replaced`, `a_connection_header_cannot_remove_the_peer_headers`, `hop_by_hop_headers_do_not_pass`, `an_upgrade_request_keeps_its_upgrade_headers`, `an_upgrade_header_without_the_connection_token_is_not_an_upgrade`).

To see the tests fail first, temporarily make `prepare_request` an empty body: `client_sent_peer_headers_are_replaced` then fails with the client's `127.0.0.1:1` values still present. Restore the body.

- [ ] **Step 3: Lint**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 4: Commit**

```bash
git add native/crates/omlx-server/src/lib.rs native/crates/omlx-server/src/headers.rs
git commit -m "feat: add front door header rules for the worker hop

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 3: Streamed Unix-socket reverse proxy

**Model:** opus
**Chain:** front-door
**Depends on:** 1, 2

The core of the front door (design 7, B3, R10). Each client request gets its own upstream HTTP/1.1 connection to the worker's Unix socket. The connection driver task is owned by a guard (`Connection`) that aborts it on drop, and the guard travels inside the response body (`Tied`), so the upstream connection closes exactly when hyper drops the response body: when the client goes away mid-stream, and also when it goes away before the answer starts (hyper drops the pending request future, which owns the guard). uvicorn then reports `http.disconnect`, which is the abort path of E3. Bodies stream in both directions without buffering. The request target is reduced to origin form, the headers go through `headers::prepare_request`, and response hop-by-hop headers are stripped. Any path that percent-decodes to `/_engine` or `/_engine/...` is answered 404 by the front door itself (R10), in FastAPI's error shape `{"detail":"Not Found"}`. An unreachable worker is `502 {"detail":"Bad Gateway"}`. A `Native` route answers `501 {"detail":"Not Implemented"}` (no native handlers exist yet; the dispatch is here so later phases only add handlers). The upgrade branch (a `101` answer splices client and worker connections with `copy_bidirectional`) is part of `forward` and is tested in Task 4.

`bind` resolves `host:port`, prefers the IPv4 address of a name as the Python server does, sets `SO_REUSEADDR` and listens with backlog 2048 (uvicorn's default). `accept` keeps accepting until its task is aborted; after an accept error (descriptor exhaustion) it waits 50 ms before the next attempt, because there is no event to await for descriptors becoming free.

**Files:**
- Modify: `native/crates/omlx-server/Cargo.toml` (add `percent-encoding.workspace = true` after `nix.workspace = true`)
- Create: `native/crates/omlx-server/src/proxy.rs`
- Create: `native/crates/omlx-server/src/serve.rs`
- Modify: `native/crates/omlx-server/src/lib.rs`
- Create: `native/crates/omlx-server/tests/common/mod.rs` (shared by the integration tests of Tasks 3, 4 and 5)
- Test: `native/crates/omlx-server/tests/proxy.rs`

**Interfaces:**
- Consumes: `omlx_server::routes::{BUILTIN, Owner, RouteGroup, RouteRule, owner}` (Task 1); `omlx_server::headers::{PeerInfo, Scheme, is_upgrade, prepare_request, strip_hop_by_hop}` (Task 2).
- Produces (used by Tasks 4 and 5):
  - `omlx_server::proxy::ProxyBody = BoxBody<Bytes, hyper::Error>`
  - `omlx_server::proxy::Upstream` (`Clone, Debug`): `pub fn new(socket: impl Into<PathBuf>) -> Self`, `pub async fn forward(&self, request: Request<Incoming>, info: PeerInfo) -> Response<ProxyBody>`, `pub async fn answers_health(&self) -> bool` (true when `GET /health` gets any HTTP answer)
  - `omlx_server::proxy::json_error(status: StatusCode, detail: &'static str) -> Response<ProxyBody>`
  - `omlx_server::serve::FrontDoor` (`Clone, Debug`): `pub fn new(upstream: Upstream, rules: &'static [RouteRule]) -> Self`, `pub async fn handle(&self, request: Request<Incoming>, info: PeerInfo) -> Response<ProxyBody>`
  - `omlx_server::serve::bind(address: &str) -> io::Result<TcpListener>` (async)
  - `omlx_server::serve::accept(listener: TcpListener, tls: Option<TlsAcceptor>, door: Arc<FrontDoor>)` (async, never returns)
  - Test helpers in `tests/common/mod.rs`: `PATIENCE` (20 s), `Host { socket, .. }`, `host(app: Router) -> Host`, `serve_on(socket: &Path, app: Router)`, `door(socket, rules, tls) -> SocketAddr` (async), `Answer { status, headers, body }` with `header(name) -> Vec<&str>`, `read_until(stream, text, marker)`, `read_answer(stream) -> Answer`.

- [ ] **Step 1: Add the dependency and the shared test helpers**

In `native/crates/omlx-server/Cargo.toml`, add the line `percent-encoding.workspace = true` directly after `nix.workspace = true` in `[dependencies]`.

Create `native/crates/omlx-server/tests/common/mod.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
// Each test binary uses its own part of this module.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use omlx_server::proxy::Upstream;
use omlx_server::routes::RouteRule;
use omlx_server::serve::{self, FrontDoor};
use tempfile::TempDir;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::UnixListener;
use tokio_rustls::TlsAcceptor;

pub const PATIENCE: Duration = Duration::from_secs(20);

/// An engine host stand-in: `app` served over HTTP/1.1 on a Unix socket.
pub struct Host {
    pub socket: PathBuf,
    _directory: TempDir,
}

pub fn host(app: Router) -> Host {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    serve_on(&socket, app);
    Host {
        socket,
        _directory: directory,
    }
}

pub fn serve_on(socket: &Path, app: Router) {
    let listener = UnixListener::bind(socket).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
}

/// Start a front door for `socket` on a free loopback port.
pub async fn door(
    socket: &Path,
    rules: &'static [RouteRule],
    tls: Option<TlsAcceptor>,
) -> SocketAddr {
    let listener = serve::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let door = Arc::new(FrontDoor::new(Upstream::new(socket), rules));
    tokio::spawn(serve::accept(listener, tls, door));
    address
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }
}

/// Read bytes until `text` holds `marker`; the result is everything read so far.
pub async fn read_until<S: AsyncRead + Unpin>(stream: &mut S, text: &mut String, marker: &str) {
    let mut chunk = [0u8; 1024];
    while !text.contains(marker) {
        let count = tokio::time::timeout(PATIENCE, stream.read(&mut chunk))
            .await
            .expect("the peer went silent")
            .unwrap();
        assert_ne!(count, 0, "stream ended before {marker:?}; got {text:?}");
        text.push_str(std::str::from_utf8(&chunk[..count]).unwrap());
    }
}

/// Read one response that carries a `content-length`.
pub async fn read_answer<S: AsyncRead + Unpin>(stream: &mut S) -> Answer {
    let mut text = String::new();
    read_until(stream, &mut text, "\r\n\r\n").await;
    let (head, rest) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .map(|line| line.split_once(": ").unwrap())
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .map_or(0, |(_, value)| value.parse().unwrap());
    let mut body = rest.as_bytes().to_vec();
    while body.len() < length {
        let mut chunk = [0u8; 1024];
        let count = tokio::time::timeout(PATIENCE, stream.read(&mut chunk))
            .await
            .expect("the peer went silent")
            .unwrap();
        assert_ne!(count, 0, "stream ended inside the body");
        body.extend_from_slice(&chunk[..count]);
    }
    Answer {
        status,
        headers,
        body: String::from_utf8(body).unwrap(),
    }
}
```

- [ ] **Step 2: Write the failing integration tests**

Create `native/crates/omlx-server/tests/proxy.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The reverse proxy against a stand-in engine host.

mod common;

use std::convert::Infallible;
use std::future::pending;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{AppendHeaders, IntoResponse};
use axum::routing::{any, get};
use futures_util::stream;
use omlx_server::routes::{BUILTIN, Owner, RouteGroup, RouteRule};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::{Notify, oneshot};

use common::{PATIENCE, door, host, read_answer, read_until};

struct Dropped(Option<oneshot::Sender<()>>);

impl Drop for Dropped {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

async fn teapot() -> impl IntoResponse {
    (
        StatusCode::IM_A_TEAPOT,
        [
            ("x-upstream", "yes"),
            ("connection", "x-private"),
            ("x-private", "1"),
        ],
        AppendHeaders([("set-cookie", "a=1"), ("set-cookie", "b=2")]),
        "short and stout",
    )
}

async fn echo(request: Request) -> String {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    format!(
        "{} {} {:?}\n{}",
        parts.method,
        parts.uri,
        parts.version,
        String::from_utf8_lossy(&body)
    )
}

async fn headers(headers: HeaderMap) -> String {
    let mut lines: Vec<String> = headers
        .iter()
        .map(|(name, value)| format!("{name}: {}\n", value.to_str().unwrap()))
        .collect();
    lines.sort();
    lines.concat()
}

fn app() -> Router {
    Router::new()
        .route("/teapot", get(teapot))
        .route("/echo", any(echo))
        .route("/headers", get(headers))
}

async fn send(address: SocketAddr, request: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

#[tokio::test]
async fn status_headers_and_body_pass_through() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /teapot HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let answer = read_answer(&mut stream).await;
    assert_eq!(answer.status, 418);
    assert_eq!(answer.header("x-upstream"), ["yes"]);
    assert_eq!(answer.header("set-cookie"), ["a=1", "b=2"]);
    assert_eq!(answer.header("content-length"), ["15"]);
    assert_eq!(answer.header("connection"), [] as [&str; 0]);
    assert_eq!(answer.header("x-private"), [] as [&str; 0]);
    assert_eq!(answer.body, "short and stout");
}

#[tokio::test]
async fn method_target_and_body_reach_the_host() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let request =
        "POST /echo?q=a%20b&q=%2F HTTP/1.1\r\nhost: testserver\r\ncontent-length: 5\r\n\r\nhello";
    let answer = read_answer(&mut send(address, request).await).await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, "POST /echo?q=a%20b&q=%2F HTTP/1.1\nhello");

    let chunked = "PUT /echo HTTP/1.1\r\nhost: testserver\r\ntransfer-encoding: chunked\r\n\r\n\
                   3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
    let answer = read_answer(&mut send(address, chunked).await).await;
    assert_eq!(answer.body, "PUT /echo HTTP/1.1\nabcde");

    let old = "GET /echo HTTP/1.0\r\n\r\n";
    let answer = read_answer(&mut send(address, old).await).await;
    assert_eq!(answer.body, "GET /echo HTTP/1.0\n");
}

#[tokio::test]
async fn peer_headers_describe_the_client_connection() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let request = "GET /headers HTTP/1.1\r\nhost: testserver\r\nx-omlx-peer: 10.9.8.7:1\r\n\
                   X-Omlx-Local: 10.9.8.7:2\r\nx-omlx-scheme: https\r\nconnection: x-omlx-peer\r\n\
                   x-forwarded-for: 203.0.113.9\r\n\r\n";
    let mut stream = send(address, request).await;
    let client = stream.local_addr().unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!(
        answer.body,
        format!(
            "host: testserver\nx-forwarded-for: 203.0.113.9\nx-omlx-local: {address}\n\
             x-omlx-peer: {client}\nx-omlx-scheme: http\n"
        )
    );
}

#[tokio::test]
async fn engine_paths_are_not_reachable() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let host = host(Router::new().fallback(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { "reached the host" }
    }));
    let address = door(&host.socket, BUILTIN, None).await;
    for target in [
        "/_engine",
        "/_engine/",
        "/_engine/v1/generate?x=1",
        "/%5Fengine/v1/generate",
        "/_%65ngine/v1/generate",
        "/%5f%65ngine",
    ] {
        let request =
            format!("POST {target} HTTP/1.1\r\nhost: testserver\r\ncontent-length: 0\r\n\r\n");
        let answer = read_answer(&mut send(address, &request).await).await;
        assert_eq!(
            (answer.status, answer.body.as_str()),
            (404, "{\"detail\":\"Not Found\"}"),
            "{target}"
        );
        assert_eq!(answer.header("content-type"), ["application/json"]);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let request = "GET /_engineering HTTP/1.1\r\nhost: testserver\r\n\r\n";
    let answer = read_answer(&mut send(address, request).await).await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (200, "reached the host")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_native_route_is_not_forwarded() {
    static RULES: [RouteRule; 1] = [RouteRule {
        method: Method::GET,
        pattern: "/teapot",
        group: RouteGroup::Health,
        default: Owner::Native,
    }];
    let host = host(app());
    let address = door(&host.socket, &RULES, None).await;
    let answer =
        read_answer(&mut send(address, "GET /teapot HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (501, "{\"detail\":\"Not Implemented\"}")
    );
    let answer =
        read_answer(&mut send(address, "GET /echo HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(answer.status, 200);
}

#[tokio::test]
async fn a_missing_host_is_a_bad_gateway() {
    let directory = tempfile::tempdir().unwrap();
    let address = door(&directory.path().join("absent.sock"), BUILTIN, None).await;
    let answer =
        read_answer(&mut send(address, "GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n").await)
            .await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (502, "{\"detail\":\"Bad Gateway\"}")
    );
}

#[tokio::test]
async fn a_stream_arrives_chunk_by_chunk() {
    let release = Arc::new(Notify::new());
    let gate = release.clone();
    let host = host(Router::new().route(
        "/stream",
        get(move || async move {
            Body::from_stream(stream::unfold(0u8, move |step| {
                let gate = gate.clone();
                async move {
                    match step {
                        0 => Some((Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")), 1)),
                        1 => {
                            gate.notified().await;
                            Some((Ok(Bytes::from_static(b"data: two\n\n")), 2))
                        }
                        _ => None,
                    }
                }
            }))
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let mut text = String::new();
    read_until(&mut stream, &mut text, "data: one\n\n").await;
    assert!(!text.contains("data: two"), "{text:?}");
    release.notify_one();
    read_until(&mut stream, &mut text, "0\r\n\r\n").await;
    assert!(text.contains("data: two\n\n"), "{text:?}");
}

#[tokio::test]
async fn closing_the_client_mid_stream_closes_the_host_connection() {
    let (sender, dropped) = oneshot::channel();
    let slot = Arc::new(Mutex::new(Some(sender)));
    let host = host(Router::new().route(
        "/stream",
        get(move || async move {
            let guard = Dropped(slot.lock().unwrap().take());
            Body::from_stream(stream::unfold((0u8, guard), |(step, guard)| async move {
                if step == 1 {
                    pending::<()>().await;
                }
                Some((
                    Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")),
                    (1, guard),
                ))
            }))
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let mut stream = send(address, "GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    let mut text = String::new();
    read_until(&mut stream, &mut text, "data: one\n\n").await;
    drop(stream);
    tokio::time::timeout(PATIENCE, dropped)
        .await
        .expect("the host never saw the disconnect")
        .unwrap();
}

#[tokio::test]
async fn closing_the_client_before_the_answer_closes_the_host_connection() {
    let (sender, dropped) = oneshot::channel();
    let slot = Arc::new(Mutex::new(Some(sender)));
    let entered = Arc::new(Notify::new());
    let reached = entered.clone();
    let host = host(Router::new().route(
        "/slow",
        get(move || async move {
            let _guard = Dropped(slot.lock().unwrap().take());
            reached.notify_one();
            pending::<()>().await
        }),
    ));
    let address = door(&host.socket, BUILTIN, None).await;
    let stream = send(address, "GET /slow HTTP/1.1\r\nhost: testserver\r\n\r\n").await;
    tokio::time::timeout(PATIENCE, entered.notified())
        .await
        .expect("the request never reached the host");
    drop(stream);
    tokio::time::timeout(PATIENCE, dropped)
        .await
        .expect("the host never saw the disconnect")
        .unwrap();
}
```

- [ ] **Step 3: Run them to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --test proxy`
Expected: compile error `unresolved import omlx_server::proxy` (and `omlx_server::serve`).

- [ ] **Step 4: Write the proxy**

Create `native/crates/omlx-server/src/proxy.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Streamed reverse proxy to an engine host on a Unix socket.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::header::{CONTENT_TYPE, HOST, HeaderValue};
use http::{Method, Request, Response, StatusCode, Uri};
use http_body::{Body, Frame, SizeHint};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use pin_project_lite::pin_project;
use tokio::net::UnixStream;
use tokio::task::JoinHandle;

use crate::headers::{self, PeerInfo};

/// The body of every response the front door writes.
pub type ProxyBody = BoxBody<Bytes, hyper::Error>;

/// An engine host that speaks HTTP/1.1 on a Unix socket.
#[derive(Clone, Debug)]
pub struct Upstream {
    socket: Arc<Path>,
}

/// Closes the upstream connection when the request it carries is dropped.
struct Connection(JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pin_project! {
    struct Tied<B> {
        #[pin]
        body: B,
        connection: Connection,
    }
}

impl<B: Body> Body for Tied<B> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.project().body.poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

impl Upstream {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: Arc::from(socket.into()),
        }
    }

    /// Forward one request and stream the answer back. Each request gets its own
    /// connection, which closes as soon as the client goes away, so the engine
    /// host sees the disconnect.
    pub async fn forward(
        &self,
        mut request: Request<Incoming>,
        info: PeerInfo,
    ) -> Response<ProxyBody> {
        let upgrade =
            headers::is_upgrade(request.headers()).then(|| hyper::upgrade::on(&mut request));
        *request.uri_mut() = origin_form(request.uri());
        headers::prepare_request(request.headers_mut(), &info);

        let Ok((mut sender, connection)) = self.connect().await else {
            return bad_gateway();
        };
        let Ok(mut response) = sender.send_request(request).await else {
            return bad_gateway();
        };
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            let Some(client) = upgrade else {
                return bad_gateway();
            };
            let host = hyper::upgrade::on(&mut response);
            tokio::spawn(async move {
                let _connection = connection;
                if let (Ok(client), Ok(host)) = tokio::join!(client, host) {
                    let (mut client, mut host) = (TokioIo::new(client), TokioIo::new(host));
                    // Either side closing ends the tunnel; there is nobody to report an error to.
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut host).await;
                }
            });
            return response.map(|_| empty());
        }
        headers::strip_hop_by_hop(response.headers_mut());
        response.map(|body| Tied { body, connection }.boxed())
    }

    /// Whether the engine host answers `GET /health`, with any status.
    pub async fn answers_health(&self) -> bool {
        let Ok((mut sender, _connection)) = self.connect::<Empty<Bytes>>().await else {
            return false;
        };
        let request = Request::builder()
            .method(Method::GET)
            .uri("/health")
            .header(HOST, "omlx-server")
            .body(Empty::new());
        match request {
            Ok(request) => sender.send_request(request).await.is_ok(),
            Err(_) => false,
        }
    }

    async fn connect<B>(
        &self,
    ) -> Result<(SendRequest<B>, Connection), Box<dyn std::error::Error + Send + Sync>>
    where
        B: Body + Send + 'static,
        B::Data: Send,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let stream = UnixStream::connect(&self.socket).await?;
        let (sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
        let driver = tokio::spawn(async move {
            // The request future reports a failed exchange; the driver has nothing to add.
            let _ = connection.with_upgrades().await;
        });
        Ok((sender, Connection(driver)))
    }
}

fn origin_form(uri: &Uri) -> Uri {
    uri.path_and_query()
        .and_then(|target| Uri::try_from(target.as_str()).ok())
        .unwrap_or_else(|| Uri::from_static("/"))
}

fn empty() -> ProxyBody {
    Empty::new().map_err(|never| match never {}).boxed()
}

/// A JSON error body in the shape FastAPI gives its own errors.
pub fn json_error(status: StatusCode, detail: &'static str) -> Response<ProxyBody> {
    let body = Full::new(Bytes::from(format!("{{\"detail\":\"{detail}\"}}")))
        .map_err(|never| match never {})
        .boxed();
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

fn bad_gateway() -> Response<ProxyBody> {
    json_error(StatusCode::BAD_GATEWAY, "Bad Gateway")
}
```

- [ ] **Step 5: Write the listener side**

Create `native/crates/omlx-server/src/serve.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Client-facing listeners: accept, terminate TLS, hand each request to its owner.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpSocket, TcpStream, lookup_host};
use tokio_rustls::TlsAcceptor;
use tracing::{debug, warn};

use crate::headers::{PeerInfo, Scheme};
use crate::proxy::{ProxyBody, Upstream, json_error};
use crate::routes::{self, Owner, RouteRule};

// uvicorn's default, so as many clients can wait while the engine host starts.
const BACKLOG: u32 = 2048;

/// Decides who answers a request and gets the answer.
#[derive(Clone, Debug)]
pub struct FrontDoor {
    upstream: Upstream,
    rules: &'static [RouteRule],
}

impl FrontDoor {
    pub fn new(upstream: Upstream, rules: &'static [RouteRule]) -> Self {
        Self { upstream, rules }
    }

    pub async fn handle(&self, request: Request<Incoming>, info: PeerInfo) -> Response<ProxyBody> {
        // The engine host matches routes on the decoded path, so the checks here do too.
        let path = percent_decode_str(request.uri().path()).decode_utf8_lossy();
        if path == "/_engine" || path.starts_with("/_engine/") {
            return json_error(StatusCode::NOT_FOUND, "Not Found");
        }
        match routes::owner(self.rules, request.method(), &path) {
            Owner::Python | Owner::Shadow => self.upstream.forward(request, info).await,
            Owner::Native => json_error(StatusCode::NOT_IMPLEMENTED, "Not Implemented"),
        }
    }
}

/// Bind a listening socket on `address` (`host:port`). A host name binds its IPv4
/// address when it has one, as the Python server does.
pub async fn bind(address: &str) -> io::Result<TcpListener> {
    let candidates: Vec<SocketAddr> = lookup_host(address).await?.collect();
    let target = candidates
        .iter()
        .find(|candidate| candidate.is_ipv4())
        .or(candidates.first())
        .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "no address to bind"))?;
    let socket = match target {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    socket.set_reuseaddr(true)?;
    socket.bind(*target)?;
    socket.listen(BACKLOG)
}

/// Accept connections until the task is aborted.
pub async fn accept(listener: TcpListener, tls: Option<TlsAcceptor>, door: Arc<FrontDoor>) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                warn!(%error, "accept failed");
                // Out of descriptors: give running requests time to release some.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let (tls, door) = (tls.clone(), door.clone());
        tokio::spawn(async move {
            if let Err(error) = connection(stream, tls, door).await {
                debug!(%error, "connection ended");
            }
        });
    }
}

async fn connection(
    stream: TcpStream,
    tls: Option<TlsAcceptor>,
    door: Arc<FrontDoor>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    stream.set_nodelay(true)?;
    let (peer, local) = (stream.peer_addr()?, stream.local_addr()?);
    match tls {
        None => {
            serve(
                stream,
                PeerInfo {
                    peer,
                    local,
                    scheme: Scheme::Http,
                },
                door,
            )
            .await?
        }
        Some(acceptor) => {
            let stream = acceptor.accept(stream).await?;
            serve(
                stream,
                PeerInfo {
                    peer,
                    local,
                    scheme: Scheme::Https,
                },
                door,
            )
            .await?;
        }
    }
    Ok(())
}

async fn serve<S>(stream: S, info: PeerInfo, door: Arc<FrontDoor>) -> hyper::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |request| {
        let door = door.clone();
        async move { Ok::<_, Infallible>(door.handle(request, info).await) }
    });
    http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await
}
```

Replace `native/crates/omlx-server/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Front door for oMLX: listeners, route ownership, reverse proxy to engine hosts and host supervision.

pub mod headers;
pub mod proxy;
mod route_table;
pub mod routes;
pub mod serve;
```

- [ ] **Step 6: Run the tests**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server`
Expected: lib `test result: ok. 10 passed`; `tests/proxy.rs` `test result: ok. 9 passed; 0 failed` (`status_headers_and_body_pass_through`, `method_target_and_body_reach_the_host`, `peer_headers_describe_the_client_connection`, `engine_paths_are_not_reachable`, `a_native_route_is_not_forwarded`, `a_missing_host_is_a_bad_gateway`, `a_stream_arrives_chunk_by_chunk`, `closing_the_client_mid_stream_closes_the_host_connection`, `closing_the_client_before_the_answer_closes_the_host_connection`).

Run the two abort tests ten times to catch an ordering race: `for i in $(seq 10); do cargo test -p omlx-server --test proxy closing_ -q 2>&1 | grep 'test result'; done`
Expected: ten lines `test result: ok. 2 passed; 0 failed`.

- [ ] **Step 7: Lint**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 8: Commit**

```bash
git add native/crates/omlx-server/Cargo.toml native/crates/omlx-server/src/lib.rs native/crates/omlx-server/src/proxy.rs native/crates/omlx-server/src/serve.rs native/crates/omlx-server/tests/common/mod.rs native/crates/omlx-server/tests/proxy.rs
git commit -m "feat: add streamed Unix-socket reverse proxy to the front door

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 4: TLS termination and WebSocket tunnel

**Model:** sonnet
**Chain:** front-door
**Depends on:** 3

The Python server terminates TLS itself today when `settings.tls.enabled` (uvicorn with `ssl_certfile`/`ssl_keyfile`, `omlx/cli.py` `bind_listener`), so the front door must do the same with the same PEM files: certificate chain with the server certificate first, and its private key (PKCS#8, PKCS#1 or SEC1). ALPN offers only `http/1.1`, as uvicorn does. Python's `/v1/realtime` and `/v1/audio/transcriptions/realtime` are WebSocket routes; the upgrade branch already in `Upstream::forward` (Task 3) tunnels them, and this task proves it, including the `x-omlx-scheme` the worker receives over TLS.

**Files:**
- Create: `native/crates/omlx-server/src/tls.rs`
- Modify: `native/crates/omlx-server/src/lib.rs`
- Test: `native/crates/omlx-server/tests/tunnel.rs`

**Interfaces:**
- Consumes: `omlx_server::routes::BUILTIN` (Task 1); `tests/common/mod.rs` helpers `door`, `host`, `read_answer` (Task 3); `Upstream::forward` upgrade handling (Task 3).
- Produces (used by Task 5), in `omlx_server::tls`:
  - `pub enum TlsError { Pem { path: String, source: rustls_pki_types::pem::Error }, Identity(rustls::Error) }` (`thiserror`, messages `cannot read {path}: {source}` and `certificate and key do not form a usable TLS identity: {0}`)
  - `pub fn acceptor(certificate: &Path, key: &Path) -> Result<tokio_rustls::TlsAcceptor, TlsError>`

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-server/tests/tunnel.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! WebSocket tunnelling and TLS termination against a stand-in engine host.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message as HostMessage, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use omlx_server::routes::BUILTIN;
use omlx_server::tls::{self, TlsError};
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::{Error, Message};

use common::{door, host, read_answer};

fn scheme(headers: &HeaderMap) -> String {
    headers["x-omlx-scheme"].to_str().unwrap().to_owned()
}

async fn relay(headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let scheme = scheme(&headers);
    upgrade.on_upgrade(move |mut socket| async move {
        // Reading on after the close frame lets the host finish the closing handshake.
        while let Some(Ok(message)) = socket.recv().await {
            if let HostMessage::Text(text) = message {
                let reply = HostMessage::Text(format!("{scheme}:{text}").into());
                if socket.send(reply).await.is_err() {
                    break;
                }
            }
        }
    })
}

fn app() -> Router {
    Router::new()
        .route("/v1/realtime", get(relay))
        .route(
            "/refused",
            get(|| async { (StatusCode::FORBIDDEN, "no").into_response() }),
        )
        .route(
            "/scheme",
            get(|headers: HeaderMap| async move { scheme(&headers) }),
        )
}

#[tokio::test]
async fn a_websocket_is_tunnelled_both_ways() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let (mut socket, response) =
        tokio_tungstenite::connect_async(format!("ws://{address}/v1/realtime"))
            .await
            .unwrap();
    assert_eq!(response.status(), 101);
    for word in ["first", "second"] {
        socket.send(Message::Text(word.into())).await.unwrap();
        let reply = socket.next().await.unwrap().unwrap();
        assert_eq!(reply, Message::Text(format!("http:{word}").into()));
    }
    socket.close(None).await.unwrap();
    assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
    assert!(socket.next().await.is_none());
}

#[tokio::test]
async fn a_refused_upgrade_is_an_ordinary_answer() {
    let host = host(app());
    let address = door(&host.socket, BUILTIN, None).await;
    let refused = tokio_tungstenite::connect_async(format!("ws://{address}/refused")).await;
    let Err(Error::Http(response)) = refused else {
        panic!("the upgrade went through");
    };
    assert_eq!(response.status(), 403);
    assert_eq!(response.body().as_deref(), Some(b"no".as_slice()));
}

#[tokio::test]
async fn tls_is_terminated_and_reported_to_the_host() {
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = (
        directory.path().join("cert.pem"),
        directory.path().join("key.pem"),
    );
    std::fs::write(&certificate, identity.cert.pem()).unwrap();
    std::fs::write(&key, identity.signing_key.serialize_pem()).unwrap();

    let host = host(app());
    let acceptor = tls::acceptor(&certificate, &key).unwrap();
    let address = door(&host.socket, BUILTIN, Some(acceptor)).await;

    let mut roots = RootCertStore::empty();
    roots.add(identity.cert.der().clone()).unwrap();
    let client = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(client));
    let stream = TcpStream::connect(address).await.unwrap();
    let mut stream = connector
        .connect(ServerName::try_from("localhost").unwrap(), stream)
        .await
        .unwrap();
    stream
        .write_all(b"GET /scheme HTTP/1.1\r\nhost: localhost\r\n\r\n")
        .await
        .unwrap();
    let answer = read_answer(&mut stream).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "https"));
}

#[tokio::test]
async fn unusable_tls_files_are_named() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing.pem");
    let Err(TlsError::Pem { path, .. }) = tls::acceptor(&missing, &missing) else {
        panic!("a missing certificate was accepted");
    };
    assert_eq!(path, missing.display().to_string());

    let identity = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let other = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let (certificate, key) = (
        directory.path().join("cert.pem"),
        directory.path().join("key.pem"),
    );
    std::fs::write(&certificate, identity.cert.pem()).unwrap();
    std::fs::write(&key, other.signing_key.serialize_pem()).unwrap();
    assert!(matches!(
        tls::acceptor(&certificate, &key),
        Err(TlsError::Identity(_))
    ));
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --test tunnel`
Expected: compile error `unresolved import omlx_server::tls`.

- [ ] **Step 3: Write the acceptor**

Create `native/crates/omlx-server/src/tls.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! TLS termination with the certificate files the Python server uses.

use std::path::Path;
use std::sync::Arc;

use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::TlsAcceptor;

/// Why the TLS listener cannot start.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("cannot read {path}: {source}")]
    Pem {
        path: String,
        source: rustls_pki_types::pem::Error,
    },
    #[error("certificate and key do not form a usable TLS identity: {0}")]
    Identity(#[from] rustls::Error),
}

/// Build the acceptor from a PEM certificate chain (server certificate first) and its PEM key.
pub fn acceptor(certificate: &Path, key: &Path) -> Result<TlsAcceptor, TlsError> {
    let pem = |path: &Path| {
        let path = path.display().to_string();
        move |source| TlsError::Pem { path, source }
    };
    let chain = CertificateDer::pem_file_iter(certificate)
        .map_err(pem(certificate))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(pem(certificate))?;
    let key = PrivateKeyDer::from_pem_file(key).map_err(pem(key))?;
    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(chain, key)?;
    // The engine host speaks HTTP/1.1 only, as uvicorn does when it terminates TLS itself.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}
```

Replace `native/crates/omlx-server/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Front door for oMLX: listeners, route ownership, reverse proxy to engine hosts and host supervision.

pub mod headers;
pub mod proxy;
mod route_table;
pub mod routes;
pub mod serve;
pub mod tls;
```

- [ ] **Step 4: Run the tests**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --test tunnel`
Expected: `test result: ok. 4 passed; 0 failed` (`a_websocket_is_tunnelled_both_ways`, `a_refused_upgrade_is_an_ordinary_answer`, `tls_is_terminated_and_reported_to_the_host`, `unusable_tls_files_are_named`).

- [ ] **Step 5: Lint**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 6: Commit**

```bash
git add native/crates/omlx-server/src/lib.rs native/crates/omlx-server/src/tls.rs native/crates/omlx-server/tests/tunnel.rs
git commit -m "feat: terminate TLS and tunnel WebSockets in the front door

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 5: Supervisor binary and `make native`

**Model:** opus
**Chain:** front-door
**Depends on:** 3, 4

The `omlx-server` binary (design 7 and B1). Start-up order: parse arguments, load the TLS identity, bind every listener (a taken port fails here, before any child exists, with `Error: cannot bind <addr>` and exit code 1), print `Binding server at http://<addr>` per plain listener and `Binding HTTPS at https://<addr>` per TLS listener, then start the worker command given after `--` (if any) in its own process group with a piped stdin that only the front door holds (the lifeline), and only when the worker answers `GET /health` (any status; it is polled every 25 ms because the socket file appears at an unknown time) start accepting and print `Starting server at http://<addr>` / `Starting HTTPS at https://<addr>`. Connections that arrive earlier wait in the listen backlog. Shared fate: when the worker exits, the front door exits the same way (same exit code, or re-raises the same signal after restoring its default disposition). SIGTERM and SIGINT stop accepting and are forwarded to the worker; the front door then waits for the worker and exits like it. Without a worker command (used by the tests and by Task 8's pytest plugin), a signal ends the front door with code 0. If the front door is killed with SIGKILL, the worker reads EOF on stdin (Task 7 exits on it). The output lines match those of `omlx serve` so logs and the app read the same.

CLI (clap): `--listen HOST:PORT` (repeatable), `--tls-listen HOST:PORT` (repeatable, requires `--tls-cert FILE` and `--tls-key FILE`), `--upstream-uds PATH` (required), `--log-level LEVEL` (default `info`; `trace`, `debug`, `info`, `warning`, `error`, `critical`; tracing goes to stderr), then `-- COMMAND...`.

**Files:**
- Create: `native/crates/omlx-server/src/supervisor.rs`
- Modify: `native/crates/omlx-server/src/main.rs` (replace the stub)
- Modify: `native/crates/omlx-server/src/lib.rs`
- Test: `native/crates/omlx-server/tests/supervisor.rs`
- Modify: `Makefile` (add `native` to `.PHONY` and the `native` target)

**Interfaces:**
- Consumes: `omlx_server::serve::{self, FrontDoor}` (`bind`, `accept`), `omlx_server::proxy::Upstream` (`new`, `answers_health`), `omlx_server::routes::BUILTIN`, `omlx_server::headers::Scheme`, `omlx_server::tls` (`acceptor`) from Tasks 1 to 4; test helpers `PATIENCE`, `read_answer`, `serve_on` from `tests/common/mod.rs`.
- Produces:
  - `omlx_server::supervisor::Host`: `pub fn spawn(command: &[OsString]) -> io::Result<Self>`, `pub fn signal(&self, signal: nix::sys::signal::Signal)`, `pub async fn wait(&mut self) -> io::Result<ExitStatus>`
  - `omlx_server::supervisor::healthy(upstream: &Upstream)` (async, resolves when `/health` answers)
  - `omlx_server::supervisor::exit_like(status: ExitStatus) -> !`
  - The binary contract used by Task 7 (`omlx serve` builds this command line) and Task 8 (the plugin reads the `Starting server at http://` line): `omlx-server [--listen A]... [--tls-listen A --tls-cert F --tls-key F] --upstream-uds S [--log-level L] [-- COMMAND...]`.
  - `make native [PYTHON=...]`: release build, then copies `native/target/release/omlx-server` into the directory of `$(PYTHON)`'s `sys.executable`.

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-server/tests/supervisor.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The `omlx-server` binary: supervision of the engine host and start-up order.

mod common;

use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;

use axum::Router;
use axum::routing::get;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdout, Command};

use common::{PATIENCE, read_answer, serve_on};

struct Door {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
}

impl Door {
    /// Start the binary with an unused socket path and `script` as the engine host.
    fn with_host(script: &str) -> Self {
        Self::start(&[
            "--listen",
            "127.0.0.1:0",
            "--upstream-uds",
            "/nonexistent/host.sock",
            "--",
            "sh",
            "-c",
            script,
        ])
    }

    fn start(arguments: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_omlx-server"))
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, output }
    }

    async fn line(&mut self) -> String {
        tokio::time::timeout(PATIENCE, self.output.next_line())
            .await
            .expect("the front door printed nothing")
            .unwrap()
            .expect("the front door closed its output")
    }

    async fn status(&mut self) -> std::process::ExitStatus {
        tokio::time::timeout(PATIENCE, self.child.wait())
            .await
            .expect("the front door kept running")
            .unwrap()
    }

    fn signal(&self, signal: Signal) {
        let id = self.child.id().unwrap();
        kill(Pid::from_raw(id.cast_signed()), signal).unwrap();
    }
}

#[tokio::test]
async fn the_exit_code_of_the_host_becomes_the_exit_code() {
    let mut door = Door::with_host("exit 7");
    assert_eq!(door.status().await.code(), Some(7));
}

#[tokio::test]
async fn a_signal_that_ends_the_host_ends_the_front_door_the_same_way() {
    for (script, number) in [("kill -TERM $$", 15), ("kill -KILL $$", 9)] {
        let mut door = Door::with_host(script);
        let status = door.status().await;
        assert_eq!(
            (status.code(), status.signal()),
            (None, Some(number)),
            "{script}"
        );
    }
}

#[tokio::test]
async fn termination_is_passed_to_the_host() {
    for (signal, code) in [(Signal::SIGTERM, 42), (Signal::SIGINT, 43)] {
        let script = "sleep 600 & trap \"kill $!; exit 42\" TERM; trap \"kill $!; exit 43\" INT; echo ready; wait";
        let mut door = Door::with_host(script);
        assert!(
            door.line()
                .await
                .starts_with("Binding server at http://127.0.0.1:")
        );
        assert_eq!(door.line().await, "ready");
        door.signal(signal);
        assert_eq!(door.status().await.code(), Some(code));
    }
}

#[tokio::test]
async fn the_host_reads_end_of_file_when_the_front_door_is_killed() {
    let mut door = Door::with_host("echo ready; cat >/dev/null; echo lifeline closed");
    assert!(
        door.line()
            .await
            .starts_with("Binding server at http://127.0.0.1:")
    );
    assert_eq!(door.line().await, "ready");
    door.signal(Signal::SIGKILL);
    assert_eq!(door.status().await.signal(), Some(9));
    assert_eq!(door.line().await, "lifeline closed");
}

#[tokio::test]
async fn requests_wait_for_the_host_instead_of_failing() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let mut door = Door::start(&[
        "--listen",
        "127.0.0.1:0",
        "--upstream-uds",
        socket.to_str().unwrap(),
    ]);
    let bound = door.line().await;
    let address = bound
        .strip_prefix("Binding server at http://")
        .unwrap()
        .to_owned();

    let mut early = TcpStream::connect(&address).await.unwrap();
    early
        .write_all(b"GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    serve_on(
        &socket,
        Router::new().route("/health", get(|| async { "up" })),
    );

    assert_eq!(
        door.line().await,
        format!("Starting server at http://{address}")
    );
    let answer = read_answer(&mut early).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "up"));

    door.signal(Signal::SIGTERM);
    assert_eq!(door.status().await.code(), Some(0));
}

#[tokio::test]
async fn a_taken_port_is_reported_and_fails() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap().to_string();
    let mut door = Door::start(&[
        "--listen",
        &address,
        "--upstream-uds",
        "/nonexistent/host.sock",
    ]);
    assert_eq!(door.status().await.code(), Some(1));
    let mut errors = String::new();
    door.child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .await
        .unwrap();
    assert!(
        errors.starts_with(&format!("Error: cannot bind {address}\n")),
        "{errors}"
    );
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --test supervisor`
Expected: 6 failed; the stub `main` exits at once with code 0, so for example `the_exit_code_of_the_host_becomes_the_exit_code` fails with `left: Some(0)` / `right: Some(7)` and the others with `the front door closed its output`.

- [ ] **Step 3: Write the supervisor module**

Create `native/crates/omlx-server/src/supervisor.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Supervision of the engine host: start it, pass signals on, share its fate.

use std::ffi::OsString;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use nix::sys::signal::{self, SigHandler, Signal};
use nix::unistd::Pid;
use tokio::process::{Child, ChildStdin, Command};

use crate::proxy::Upstream;

const HEALTH_POLL: Duration = Duration::from_millis(25);

/// A running engine host. Its stdin is the lifeline: a pipe whose write end only
/// the front door holds, so the host reads end-of-file when the front door is gone.
pub struct Host {
    child: Child,
    _lifeline: ChildStdin,
}

impl Host {
    /// Start `command` in its own process group, so that a terminal's Ctrl-C reaches
    /// the host once, through the front door, and not a second time directly.
    pub fn spawn(command: &[OsString]) -> io::Result<Self> {
        let (program, arguments) = command
            .split_first()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty host command"))?;
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let lifeline = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("host started without a lifeline"))?;
        Ok(Self {
            child,
            _lifeline: lifeline,
        })
    }

    /// Deliver `signal` to the host. A host that already exited is not an error.
    pub fn signal(&self, signal: Signal) {
        if let Some(id) = self.child.id() {
            let _ = signal::kill(Pid::from_raw(id.cast_signed()), signal);
        }
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}

/// Resolve once the engine host answers `GET /health`.
pub async fn healthy(upstream: &Upstream) {
    while !upstream.answers_health().await {
        tokio::time::sleep(HEALTH_POLL).await;
    }
}

/// End this process the way the host ended: with its exit code, or by its signal.
pub fn exit_like(status: ExitStatus) -> ! {
    if let Some(number) = status.signal()
        && let Ok(signal) = Signal::try_from(number)
    {
        // SAFETY: restoring the default disposition installs no handler code.
        let _ = unsafe { signal::signal(signal, SigHandler::SigDfl) };
        let _ = signal::raise(signal);
    }
    std::process::exit(status.code().unwrap_or(1))
}
```

The `unsafe` block is the only one in the crate (Global Constraints allow it): `nix::sys::signal::signal` is `unsafe` because installing a handler can run arbitrary code; `SigDfl` installs none.

Replace `native/crates/omlx-server/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Front door for oMLX: listeners, route ownership, reverse proxy to engine hosts and host supervision.

pub mod headers;
pub mod proxy;
mod route_table;
pub mod routes;
pub mod serve;
pub mod supervisor;
pub mod tls;
```

- [ ] **Step 4: Write the binary**

Replace `native/crates/omlx-server/src/main.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0

use std::ffi::OsString;
use std::future::pending;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use nix::sys::signal::Signal;
use omlx_server::headers::Scheme;
use omlx_server::proxy::Upstream;
use omlx_server::routes::BUILTIN;
use omlx_server::serve::{self, FrontDoor};
use omlx_server::supervisor::{self, Host};
use omlx_server::tls;
use tokio::signal::unix::{SignalKind, signal};
use tracing::Level;

/// The oMLX front door: owns the listening sockets and forwards to an engine host.
#[derive(Parser)]
#[command(name = "omlx-server", version)]
struct Arguments {
    /// Serve plain HTTP on HOST:PORT. Repeat for more addresses.
    #[arg(long, value_name = "HOST:PORT")]
    listen: Vec<String>,
    /// Serve HTTPS on HOST:PORT. Repeat for more addresses.
    #[arg(long, value_name = "HOST:PORT", requires_all = ["tls_cert", "tls_key"])]
    tls_listen: Vec<String>,
    /// PEM certificate chain for HTTPS, server certificate first.
    #[arg(long, value_name = "FILE")]
    tls_cert: Option<PathBuf>,
    /// PEM private key that matches --tls-cert.
    #[arg(long, value_name = "FILE")]
    tls_key: Option<PathBuf>,
    /// Unix socket of the engine host.
    #[arg(long, value_name = "PATH")]
    upstream_uds: PathBuf,
    /// One of trace, debug, info, warning, error, critical.
    #[arg(long, default_value = "info")]
    log_level: String,
    /// Engine host command to start and supervise. Without it the socket must be served already.
    #[arg(last = true, value_name = "COMMAND")]
    host: Vec<OsString>,
}

fn level(name: &str) -> Level {
    match name {
        "trace" => Level::TRACE,
        "debug" => Level::DEBUG,
        "warning" => Level::WARN,
        "error" | "critical" => Level::ERROR,
        _ => Level::INFO,
    }
}

async fn host_exit(host: &mut Option<Host>) -> std::io::Result<ExitStatus> {
    match host {
        Some(host) => host.wait().await,
        None => pending().await,
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments = Arguments::parse();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level(&arguments.log_level))
        .init();

    let acceptor = match (&arguments.tls_cert, &arguments.tls_key) {
        (Some(certificate), Some(key)) => Some(tls::acceptor(certificate, key)?),
        _ => None,
    };
    let mut listeners = Vec::new();
    for (addresses, scheme) in [
        (&arguments.listen, Scheme::Http),
        (&arguments.tls_listen, Scheme::Https),
    ] {
        for address in addresses {
            let listener = serve::bind(address)
                .await
                .with_context(|| format!("cannot bind {address}"))?;
            listeners.push((listener, scheme));
        }
    }
    anyhow::ensure!(
        !listeners.is_empty(),
        "give at least one --listen or --tls-listen address"
    );
    for (listener, scheme) in &listeners {
        let address = listener.local_addr()?;
        match scheme {
            Scheme::Http => println!("Binding server at http://{address}"),
            Scheme::Https => println!("Binding HTTPS at https://{address}"),
        }
    }

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut host = match arguments.host.is_empty() {
        true => None,
        false => Some(Host::spawn(&arguments.host).context("cannot start the engine host")?),
    };
    let upstream = Upstream::new(arguments.upstream_uds);
    let door = Arc::new(FrontDoor::new(upstream.clone(), BUILTIN));

    let mut accepting = Vec::new();
    let mut ready = Box::pin(supervisor::healthy(&upstream));
    let mut started = false;
    loop {
        let received = tokio::select! {
            () = &mut ready, if !started => {
                started = true;
                for (listener, scheme) in listeners.drain(..) {
                    let address = listener.local_addr()?;
                    let tls = match scheme {
                        Scheme::Http => {
                            println!("Starting server at http://{address}");
                            None
                        }
                        Scheme::Https => {
                            println!("Starting HTTPS at https://{address}");
                            acceptor.clone()
                        }
                    };
                    accepting.push(tokio::spawn(serve::accept(listener, tls, door.clone())));
                }
                continue;
            }
            status = host_exit(&mut host) => supervisor::exit_like(status?),
            _ = terminate.recv() => Signal::SIGTERM,
            _ = interrupt.recv() => Signal::SIGINT,
        };
        for task in accepting.drain(..) {
            task.abort();
        }
        listeners.clear();
        match &host {
            Some(host) => host.signal(received),
            None => return Ok(()),
        }
    }
}
```

- [ ] **Step 5: Run the whole crate's tests**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server`
Expected: lib `10 passed`; `tests/proxy.rs` `9 passed`; `tests/supervisor.rs` `6 passed` (`the_exit_code_of_the_host_becomes_the_exit_code`, `a_signal_that_ends_the_host_ends_the_front_door_the_same_way`, `termination_is_passed_to_the_host`, `the_host_reads_end_of_file_when_the_front_door_is_killed`, `requests_wait_for_the_host_instead_of_failing`, `a_taken_port_is_reported_and_fails`); `tests/tunnel.rs` `4 passed`. 29 tests in total, 0 failed.

- [ ] **Step 6: Add the `make native` target**

In `Makefile`, change the `.PHONY` line to:

```make
.PHONY: install install-no-kernels mcp dev dev-no-kernels kernels clean-kernels web app native
```

and append at the end of the file (recipe lines start with a tab):

```make

# Build the native front door and install it next to the Python interpreter, where
# `omlx serve` looks for it when server.front_door is native. Needs a Rust toolchain.
native:
	cd native && cargo build --release -p omlx-server
	cp native/target/release/omlx-server "$$($(PYTHON) -c 'import pathlib, sys; print(pathlib.Path(sys.executable).parent)')/omlx-server"
```

- [ ] **Step 7: Check the target against a throwaway interpreter**

Run from the worktree root:

```bash
python3 -m venv --without-pip .superpowers/sdd/front-door/venv
CARGO_BUILD_JOBS=2 make native PYTHON=.superpowers/sdd/front-door/venv/bin/python3
.superpowers/sdd/front-door/venv/bin/omlx-server --help | head -1
```

Expected: the release build ends with `Finished \`release\` profile [optimized]` (about a minute on this machine), the `cp` line runs, and the last command prints `The oMLX front door: owns the listening sockets and forwards to an engine host`.

- [ ] **Step 8: Lint**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 9: Commit**

```bash
git add Makefile native/crates/omlx-server/src/lib.rs native/crates/omlx-server/src/main.rs native/crates/omlx-server/src/supervisor.rs native/crates/omlx-server/tests/supervisor.rs
git commit -m "feat: supervise the Python worker from the omlx-server binary

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 6: `server.front_door` setting and supervisor pid

**Model:** sonnet
**Chain:** front-door
**Depends on:** none (Python side; independent of Tasks 1 to 5, kept in this chain for Task 8)

Design B1 and R7. The switch is the setting `server.front_door` with values `FRONT_DOORS = ("python", "native")`, default `"python"`, read at server start (so the admin API stores it without adding it to `runtime_applied`), with a settings UI entry in the Advanced section next to the SSE keep-alive mode. The three couplings of B1 move from `os.getpid()` to the pid that stands for the server: `ServerState.server_pid` is `supervisor_pid` when this process is a worker (set by `init_server(supervisor_pid=...)`, which Task 7 calls) and `os.getpid()` otherwise. `/health` reports it, the restart route signals it (the front door forwards the SIGTERM and exits with the worker, so the app sees the process it started end), and the GPU power marker stores it (`GpuPowerLimiter(owner_pid=...)`), so a second server sees the cap as held while the front door lives, and the next start after both are gone removes it.

Cross-track edits (necessary, flag them in the task report): tracks B and C are merged, so a new `ServerSettings` field changes what their goldens record. `omlx-config` mirrors `ServerSettings` field by field and must serialize the new key in the same position (after `gpu_keep_warm_idle_window`) and validate it with the same message; the settings and web-shell goldens and the OpenAPI snapshot are regenerated with their own extractors (never edited by hand); and `omlx-web`'s locale test pins the number of `en.json` keys, which grows by the four new strings. These paths belong to tracks B and C; the edits are the smallest that keep their tests green.

The one existing-test change: `tests/test_settings.py::TestServerSettings::test_to_dict` compares `ServerSettings().to_dict()` with an exact dict; the new field adds `"front_door": "python"` as its last key. Translations: only `en.json` is edited; `apps/omlx-web/normalize_i18n.py` copies the four new keys, in English, into the other eleven files at the same position (this is what `make web` does; `make web` also rebuilds CSS, which this change does not need).

**Files:**
- Create: `tests/test_front_door_setting.py`
- Modify: `omlx/settings.py` (constant `FRONT_DOORS`, field, `from_dict`, `validate`)
- Modify: `omlx/admin/routes.py` (import, `GlobalSettingsRequest.front_door`, `_schedule_self_terminate`, `restart_server` docstring, `_global_settings_response`, `update_global_settings`)
- Modify: `omlx/server.py` (`ServerState.supervisor_pid`, `ServerState.server_pid`, `init_server(supervisor_pid=...)`, `/health`)
- Modify: `omlx/utils/gpu_power.py` (`GpuPowerLimiter(owner_pid=...)`)
- Modify: `apps/omlx-web/omlx_web/templates/dashboard/_settings.html`, `apps/omlx-web/omlx_web/static/js/dashboard.js`, `apps/omlx-web/omlx_web/i18n/en.json`, and through the normalizer the other 11 `apps/omlx-web/omlx_web/i18n/*.json`
- Modify: `tests/test_settings.py` (one added line)
- Create: `native/crates/omlx-config/tests/validate_front_door.rs`
- Modify: `native/crates/omlx-config/src/sections.rs`, `native/crates/omlx-config/src/validate.rs` (the Rust mirror of `ServerSettings`), `native/crates/omlx-web/tests/locale_paths.rs` (locale key count 2515 to 2519)
- Regenerate: `tests/conformance/goldens/unit/settings/{files,sections}.jsonl`, `tests/conformance/goldens/unit/web_shells/renders.jsonl`, `tests/conformance/goldens/http/openapi.json`

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces (used by Task 7):
  - `omlx.settings.FRONT_DOORS: tuple[str, str] = ("python", "native")`; `ServerSettings.front_door: str = "python"`
  - `omlx.server.init_server(..., supervisor_pid: int | None = None)`
  - `omlx.server.ServerState.supervisor_pid: int | None`, property `server_pid -> int`
  - `omlx.utils.gpu_power.GpuPowerLimiter(base_path, cap=None, release_delay_s=15.0, check_interval_s=1.0, owner_pid: int | None = None)`
  - Admin API: `POST /admin/api/global-settings` accepts `"front_door"`; invalid values answer 400 with detail `Invalid front_door: <value> (must be one of ['python', 'native'])`; `GET` reports `server.front_door`.

- [ ] **Step 1: Write the failing tests**

Create `tests/test_front_door_setting.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The server.front_door setting, and the supervisor pid a worker reports."""

import asyncio
import os
import signal
import sys
from types import SimpleNamespace

import pytest
from fastapi import HTTPException, Response

from omlx import server
from omlx.admin import routes as admin_routes
from omlx.settings import FRONT_DOORS, GlobalSettings, ServerSettings
from omlx.utils import gpu_power
from omlx.utils.gpu_power import GpuPowerLimiter


class FakeCap:
    supported = True

    def __init__(self):
        self.writes = []

    def read_mw(self):
        return 181795

    def write_mw(self, milliwatts):
        self.writes.append(milliwatts)
        return True


def test_front_door_defaults_to_python_and_round_trips():
    assert FRONT_DOORS == ("python", "native")
    assert ServerSettings().front_door == "python"
    assert ServerSettings.from_dict({}).front_door == "python"
    native = ServerSettings.from_dict({"front_door": "native"})
    assert native.front_door == "native"
    assert native.to_dict()["front_door"] == "native"


def test_an_unknown_front_door_is_a_validation_error(tmp_path):
    settings = GlobalSettings(base_path=tmp_path)
    assert settings.validate() == []
    settings.server.front_door = "rust"
    assert settings.validate() == [
        "Invalid front_door: rust (must be one of ['python', 'native'])"
    ]


@pytest.fixture
def admin_settings(monkeypatch, tmp_path):
    settings = GlobalSettings(base_path=tmp_path)
    monkeypatch.setitem(
        sys.modules, "omlx.server", SimpleNamespace(_server_state=SimpleNamespace())
    )
    monkeypatch.setattr(admin_routes, "_get_global_settings", lambda: settings)

    async def save(_settings):
        return None

    monkeypatch.setattr(admin_routes, "_save_global_settings_async", save)
    return settings


@pytest.mark.asyncio
async def test_admin_api_stores_the_front_door(admin_settings):
    result = await admin_routes.update_global_settings(
        admin_routes.GlobalSettingsRequest(front_door="native"), is_admin=True
    )
    assert admin_settings.server.front_door == "native"
    assert "front_door" not in result["runtime_applied"]
    response = admin_routes._global_settings_response(admin_settings)
    assert response["server"]["front_door"] == "native"


@pytest.mark.asyncio
async def test_admin_api_rejects_an_unknown_front_door(admin_settings):
    with pytest.raises(HTTPException) as raised:
        await admin_routes.update_global_settings(
            admin_routes.GlobalSettingsRequest(front_door="rust"), is_admin=True
        )
    assert raised.value.status_code == 400
    assert raised.value.detail == (
        "Invalid front_door: rust (must be one of ['python', 'native'])"
    )
    assert admin_settings.server.front_door == "python"


@pytest.mark.asyncio
async def test_health_reports_the_supervisor_pid(monkeypatch):
    monkeypatch.setattr(server._server_state, "pinned_preload_complete", True)
    monkeypatch.setattr(server._server_state, "supervisor_pid", None)
    assert (await server.health(Response()))["pid"] == os.getpid()
    monkeypatch.setattr(server._server_state, "supervisor_pid", 4242)
    assert (await server.health(Response()))["pid"] == 4242


@pytest.mark.asyncio
async def test_restart_signals_the_supervisor(monkeypatch):
    monkeypatch.setattr(server._server_state, "supervisor_pid", 4242)
    sent = asyncio.Event()
    calls = []

    def kill(pid, number):
        calls.append((pid, number))
        sent.set()

    monkeypatch.setattr(admin_routes.os, "kill", kill)
    admin_routes._schedule_self_terminate(delay=0)
    await asyncio.wait_for(sent.wait(), timeout=5)
    assert calls == [(4242, signal.SIGTERM)]


@pytest.mark.asyncio
async def test_gpu_power_marker_names_the_owner_pid(tmp_path):
    owner = os.getppid()
    limiter = GpuPowerLimiter(
        tmp_path,
        cap=FakeCap(),
        release_delay_s=60,
        check_interval_s=60,
        owner_pid=owner,
    )
    limiter.acquire(20)
    assert (tmp_path / gpu_power.MARKER_NAME).read_text() == str(owner)
    await limiter.close()


def test_recover_removes_the_cap_of_its_own_owner_pid(tmp_path):
    # A live process holds the marker: another server keeps it, its own worker does not.
    marker = tmp_path / gpu_power.MARKER_NAME
    owner = os.getppid()
    marker.write_text(str(owner))
    cap = FakeCap()
    GpuPowerLimiter(tmp_path, cap=cap).recover()
    assert cap.writes == []
    GpuPowerLimiter(tmp_path, cap=cap, owner_pid=owner).recover()
    assert cap.writes == [-1000]
    assert not marker.exists()
```

- [ ] **Step 2: Run them to verify they fail**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_setting.py -q`
Expected: collection error `ImportError: cannot import name 'FRONT_DOORS' from 'omlx.settings'`.

- [ ] **Step 3: Apply the code change**

Save the following patch as `.superpowers/sdd/front-door/task6.patch` and run `git apply .superpowers/sdd/front-door/task6.patch` from the worktree root (it must apply without fuzz; if `git apply` refuses, make the same edits by hand at the hunks shown):

```diff
diff --git a/apps/omlx-web/omlx_web/i18n/en.json b/apps/omlx-web/omlx_web/i18n/en.json
index 848384e..4bbcc6f 100644
--- a/apps/omlx-web/omlx_web/i18n/en.json
+++ b/apps/omlx-web/omlx_web/i18n/en.json
@@ -1272,6 +1272,10 @@
   "settings.advanced.sse_keepalive_mode_chunk": "Chunk (default, OpenClaw / WorkBuddy compatible)",
   "settings.advanced.sse_keepalive_mode_comment": "Comment (legacy : keep-alive)",
   "settings.advanced.sse_keepalive_mode_off": "Off (no keepalive)",
+  "settings.advanced.front_door": "HTTP Front Door",
+  "settings.advanced.front_door_hint": "Which process accepts client connections. 'Python' is the built-in server (default). 'Native' starts the omlx-server front door and runs the Python server behind it. Applies after a restart; Python is used when omlx-server is not installed.",
+  "settings.advanced.front_door_python": "Python (default)",
+  "settings.advanced.front_door_native": "Native (omlx-server)",
   "settings.language.section_label": "Language",
   "settings.language.label": "Interface Language",
   "settings.language.en": "English",
diff --git a/apps/omlx-web/omlx_web/static/js/dashboard.js b/apps/omlx-web/omlx_web/static/js/dashboard.js
index 67301aa..6c27174 100644
--- a/apps/omlx-web/omlx_web/static/js/dashboard.js
+++ b/apps/omlx-web/omlx_web/static/js/dashboard.js
@@ -181,7 +181,7 @@
             // Global settings
             globalSettings: {
                 base_path: '',
-                server: { host: '127.0.0.1', port: 8000, log_level: 'info', sse_keepalive_mode: 'chunk', burst_decode_mode: 'balanced', preserve_mid_system_cache: true, gpu_keep_warm_idle_window: 300, distributed_inference_enabled: false, distributed_inference_active: false, max_audio_upload_size: '100MB' },
+                server: { host: '127.0.0.1', port: 8000, log_level: 'info', sse_keepalive_mode: 'chunk', front_door: 'python', burst_decode_mode: 'balanced', preserve_mid_system_cache: true, gpu_keep_warm_idle_window: 300, distributed_inference_enabled: false, distributed_inference_active: false, max_audio_upload_size: '100MB' },
                 tls: { enabled: false, port: 8443, cert_file: '', key_file: '' },
                 model: { model_dirs: [''], model_fallback: false, hide_helper_models: false, single_model_mode: false },
                 memory: { prefill_memory_guard: true, memory_guard_tier: 'balanced', memory_guard_custom_ceiling_gb: 0 },
@@ -1510,6 +1510,7 @@
                             port: this.globalSettings.server.port,
                             log_level: this.globalSettings.server.log_level,
                             sse_keepalive_mode: this.globalSettings.server.sse_keepalive_mode,
+                            front_door: this.globalSettings.server.front_door,
                             burst_decode_mode: this.globalSettings.server.burst_decode_mode,
                             preserve_mid_system_cache: this.globalSettings.server.preserve_mid_system_cache,
                             gpu_keep_warm_idle_window: this.globalSettings.server.gpu_keep_warm_idle_window,
diff --git a/apps/omlx-web/omlx_web/templates/dashboard/_settings.html b/apps/omlx-web/omlx_web/templates/dashboard/_settings.html
index 5c59873..1cd50d3 100644
--- a/apps/omlx-web/omlx_web/templates/dashboard/_settings.html
+++ b/apps/omlx-web/omlx_web/templates/dashboard/_settings.html
@@ -1345,6 +1345,17 @@
                                                 <option value="off">{{ t('settings.advanced.sse_keepalive_mode_off') }}</option>
                                             </select>
                                         </div>
+                                        <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 px-4 sm:px-6 py-4">
+                                            <div class="flex-1">
+                                                <label class="text-sm text-neutral-700">{{ t('settings.advanced.front_door') }}</label>
+                                                <p class="text-xs text-neutral-400 mt-0.5">{{ t('settings.advanced.front_door_hint') }}</p>
+                                            </div>
+                                            <select x-model="globalSettings.server.front_door"
+                                                    class="w-full sm:w-64 px-3 py-2 text-sm border border-neutral-200 rounded-lg focus:ring-2 focus:ring-neutral-900 focus:border-transparent transition-all">
+                                                <option value="python">{{ t('settings.advanced.front_door_python') }}</option>
+                                                <option value="native">{{ t('settings.advanced.front_door_native') }}</option>
+                                            </select>
+                                        </div>
                                     </div>
                                 </div>
                             </div>
diff --git a/omlx/admin/routes.py b/omlx/admin/routes.py
index 6e437f2..752bb78 100644
--- a/omlx/admin/routes.py
+++ b/omlx/admin/routes.py
@@ -119,6 +119,7 @@ from ..request import live_decode_rate
 from ..torch_runtime import latest_transformers, torch_runtime
 from ..settings import (
     BURST_DECODE_MODES,
+    FRONT_DOORS,
     SPLASH_ACTIVATIONS,
     SPLASH_KV_FORMATS,
     SPLASH_MAX_CONCURRENT_REQUESTS,
@@ -815,6 +816,7 @@ class GlobalSettingsRequest(BaseModel):
     log_level: str | None = None
     server_aliases: list[str] | None = None
     sse_keepalive_mode: str | None = None
+    front_door: str | None = None  # "python" / "native"; read at server start
     auto_start_on_launch: bool | None = None
     burst_decode_mode: str | None = None  # "off" / "light" / "balanced" / "aggressive"
     preserve_mid_system_cache: bool | None = None
@@ -4901,13 +4903,17 @@ async def get_server_info(is_admin: bool = Depends(require_admin)):
 
 
 def _schedule_self_terminate(delay: float = 0.5) -> None:
-    """Schedule ``os.kill(getpid(), SIGTERM)`` on the running loop.
+    """Schedule ``os.kill(server_pid, SIGTERM)`` on the running loop.
 
     Extracted from the restart handler so tests can patch this seam
     instead of mocking ``asyncio.get_running_loop`` globally (which
-    interferes with FastAPI's TestClient portal).
+    interferes with FastAPI's TestClient portal). Behind the front door the
+    server pid is the front door's, which forwards the signal and exits
+    with this process.
     """
-    pid = os.getpid()
+    from ..server import _server_state
+
+    pid = _server_state.server_pid
 
     def _kill() -> None:
         try:
@@ -4926,7 +4932,7 @@ async def restart_server(is_admin: bool = Depends(require_admin)):
     """Trigger a server restart via the menubar supervisor.
 
     The handler does not perform the restart itself — it returns 202 and
-    schedules ``os.kill(os.getpid(), SIGTERM)`` 500ms after the response
+    schedules a SIGTERM to the server pid 500ms after the response
     is queued. The menubar app's ``ServerManager._health_check_loop``
     detects the process exit and respawns the server with a short
     backoff (~5s).
@@ -5182,6 +5188,7 @@ def _global_settings_response(global_settings):
             "log_level": global_settings.server.log_level,
             "server_aliases": list(global_settings.server.server_aliases),
             "sse_keepalive_mode": global_settings.server.sse_keepalive_mode,
+            "front_door": global_settings.server.front_door,
             "auto_start_on_launch": global_settings.server.auto_start_on_launch,
             "burst_decode_mode": global_settings.server.burst_decode_mode,
             "preserve_mid_system_cache": getattr(
@@ -5496,6 +5503,14 @@ async def update_global_settings(
             )
         global_settings.server.sse_keepalive_mode = request.sse_keepalive_mode
         runtime_applied.append("sse_keepalive_mode")
+    if request.front_door is not None:
+        if request.front_door not in FRONT_DOORS:
+            raise HTTPException(
+                status_code=400,
+                detail=f"Invalid front_door: {request.front_door} "
+                f"(must be one of {list(FRONT_DOORS)})",
+            )
+        global_settings.server.front_door = request.front_door
     if request.burst_decode_mode is not None:
         if request.burst_decode_mode not in BURST_DECODE_MODES:
             raise HTTPException(
diff --git a/omlx/server.py b/omlx/server.py
index 6e2ad03..e2e34c2 100644
--- a/omlx/server.py
+++ b/omlx/server.py
@@ -344,6 +344,14 @@ class ServerState:
     # Snapshot at init_server(). Settings may be edited while this process is
     # running, but routes, navigation, and Bonjour switch together on restart.
     distributed_inference_enabled: bool = False
+    # Pid of the front door when this process is its worker. Clients and the
+    # process supervisor know the server by that pid, not by the worker's.
+    supervisor_pid: int | None = None
+
+    @property
+    def server_pid(self) -> int:
+        """The pid that stands for the server towards clients and supervisors."""
+        return self.supervisor_pid or os.getpid()
 
 
 # Global server state instance
@@ -2555,6 +2563,7 @@ def init_server(
     scheduler_config=None,
     api_key: str | None = None,
     global_settings: object | None = None,
+    supervisor_pid: int | None = None,
 ):
     """
     Initialize server with model directories for multi-model serving.
@@ -2648,7 +2657,10 @@ def init_server(
         Path(global_settings.base_path) if global_settings else Path.home() / ".omlx"
     )
     _server_state.settings_manager = ModelSettingsManager(base_path)
-    _server_state.gpu_power_limiter = gpu_power.GpuPowerLimiter(base_path)
+    _server_state.supervisor_pid = supervisor_pid
+    _server_state.gpu_power_limiter = gpu_power.GpuPowerLimiter(
+        base_path, owner_pid=supervisor_pid
+    )
     _server_state.gpu_power_limiter.recover()
 
     # Get pinned models from settings file only (managed via admin page)
@@ -3500,7 +3512,7 @@ async def health(response: Response):
         "default_model": _server_state.default_model,
         "engine_pool": pool_status,
         "mcp": mcp_info,
-        "pid": os.getpid(),
+        "pid": _server_state.server_pid,
     }
 
 
diff --git a/omlx/settings.py b/omlx/settings.py
index f1aaef9..21f132e 100644
--- a/omlx/settings.py
+++ b/omlx/settings.py
@@ -192,6 +192,11 @@ def burst_decode_env(mode: str) -> dict[str, str]:
     }
 
 
+# Who owns the listening sockets: this process, or the omlx-server front door
+# with this process as its worker.
+FRONT_DOORS = ("python", "native")
+
+
 @dataclass
 class ServerSettings:
     """Server configuration settings."""
@@ -224,6 +229,8 @@ class ServerSettings:
     # 5 minutes). A client that talks to the server less often than this pays
     # the first-command stall on every request; raise it to cover that gap.
     gpu_keep_warm_idle_window: float = 300.0
+    # One of FRONT_DOORS; read when the server starts.
+    front_door: str = "python"
 
     def max_audio_upload_bytes(self) -> int:
         """Configured audio upload limit in bytes. Non-positive sizes raise ValueError."""
@@ -276,6 +283,7 @@ class ServerSettings:
             gpu_keep_warm_idle_window=float(
                 data.get("gpu_keep_warm_idle_window", 300.0)
             ),
+            front_door=data.get("front_door", "python"),
         )
 
 
@@ -1886,6 +1894,12 @@ class GlobalSettings:
                 f"(must be one of {valid_keepalive_modes})"
             )
 
+        if self.server.front_door not in FRONT_DOORS:
+            errors.append(
+                f"Invalid front_door: {self.server.front_door} "
+                f"(must be one of {list(FRONT_DOORS)})"
+            )
+
         try:
             audio_upload_size = parse_size(self.server.max_audio_upload_size)
             if audio_upload_size <= 0:
diff --git a/omlx/utils/gpu_power.py b/omlx/utils/gpu_power.py
index 507f174..712d47f 100644
--- a/omlx/utils/gpu_power.py
+++ b/omlx/utils/gpu_power.py
@@ -168,9 +168,13 @@ class GpuPowerLimiter:
         cap=None,
         release_delay_s: float = 15.0,
         check_interval_s: float = 1.0,
+        owner_pid: int | None = None,
     ) -> None:
         self._cap = cap if cap is not None else _get_agx()
         self._marker = Path(base_path) / MARKER_NAME
+        # A worker behind the front door marks the cap with the front door's
+        # PID, the one a process supervisor knows the server by.
+        self._owner_pid = owner_pid or os.getpid()
         self._release_delay_s = release_delay_s
         self._check_interval_s = check_interval_s
         self._active: Counter[int] = Counter()
@@ -192,7 +196,7 @@ class GpuPowerLimiter:
         except (OSError, ValueError):
             owner = 0
         # The marker holds the owner's PID; a live owner still holds its cap.
-        if owner and owner != os.getpid() and _pid_alive(owner):
+        if owner and owner != self._owner_pid and _pid_alive(owner):
             return
         if self._cap.supported:
             if not self._cap.write_mw(_UNCAPPED_MW):
@@ -281,7 +285,7 @@ class GpuPowerLimiter:
     def _mark(self) -> bool:
         try:
             self._marker.parent.mkdir(parents=True, exist_ok=True)
-            self._marker.write_text(str(os.getpid()))
+            self._marker.write_text(str(self._owner_pid))
         except OSError as e:
             logger.warning(f"Cannot write {self._marker}; not capping GPU power: {e}")
             return False
diff --git a/tests/test_settings.py b/tests/test_settings.py
index c2bc86d..e53bf1e 100644
--- a/tests/test_settings.py
+++ b/tests/test_settings.py
@@ -96,6 +96,7 @@ class TestServerSettings:
             "max_image_side_length": 2048,
             "gpu_keep_warm_interval": 0.5,
             "gpu_keep_warm_idle_window": 300.0,
+            "front_door": "python",
         }
 
     def test_from_dict_distributed_inference_is_opt_in(self):
```

- [ ] **Step 4: Propagate the new UI strings to the other languages**

Run: `python apps/omlx-web/normalize_i18n.py`
Expected: for each of the 11 non-English files a line `Normalizing <code>.json...` followed by `  Warning: 4 missing keys filled with English fallback: {...}` naming `settings.advanced.front_door`, `settings.advanced.front_door_hint`, `settings.advanced.front_door_python`, `settings.advanced.front_door_native` (set order varies), then `Done.`

Run: `git diff --stat -- apps/omlx-web/omlx_web/i18n`
Expected: `12 files changed, 48 insertions(+)`.

- [ ] **Step 5: Run the tests**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_setting.py -q`
Expected: `8 passed`.

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_setting.py tests/test_settings.py tests/test_gpu_power.py tests/test_admin_restart.py tests/test_gpu_keep_warm.py -q`
Expected: `381 passed`.

- [ ] **Step 6: Write the failing Rust mirror test**

Create `native/crates/omlx-config/tests/validate_front_door.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::Settings;
use omlx_config::pyjson::Value;

#[test]
fn front_door_defaults_to_python() {
    let settings = Settings::default();
    assert_eq!(settings.server.front_door.as_str(), Some("python"));
    assert!(settings.validate().unwrap().is_empty());
}

#[test]
fn invalid_front_door_is_reported_like_python() {
    let mut settings = Settings::default();
    settings.server.front_door = Value::Str("caddy".into());
    assert_eq!(
        settings.validate().unwrap(),
        ["Invalid front_door: caddy (must be one of ['python', 'native'])"]
    );
}
```

Run (from `native/`): `CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test validate_front_door`
Expected: two `error[E0609]: no field `front_door` on type `ServerSettings`` and `could not compile `omlx-config` (test "validate_front_door") due to 2 previous errors`.

- [ ] **Step 7: Mirror the field in `omlx-config` and update the locale count**

Save the following patch as `.superpowers/sdd/front-door/task6-mirror.patch` and run `git apply .superpowers/sdd/front-door/task6-mirror.patch` from the worktree root:

```diff
diff --git a/native/crates/omlx-config/src/sections.rs b/native/crates/omlx-config/src/sections.rs
index 61ac482..6f45c5d 100644
--- a/native/crates/omlx-config/src/sections.rs
+++ b/native/crates/omlx-config/src/sections.rs
@@ -60,6 +60,7 @@ pub struct ServerSettings {
     pub max_image_side_length: Value,
     pub gpu_keep_warm_interval: f64,
     pub gpu_keep_warm_idle_window: f64,
+    pub front_door: Value,
 }
 
 impl Default for ServerSettings {
@@ -81,6 +82,7 @@ impl Default for ServerSettings {
             max_image_side_length: Value::Int(2048),
             gpu_keep_warm_interval: 0.5,
             gpu_keep_warm_idle_window: 300.0,
+            front_door: str_value("python"),
         }
     }
 }
@@ -139,6 +141,7 @@ impl ServerSettings {
                 "gpu_keep_warm_idle_window",
                 &get(d, "gpu_keep_warm_idle_window", Value::Float(300.0)),
             )?,
+            front_door: get(d, "front_door", str_value("python")),
         })
     }
 
@@ -173,6 +176,7 @@ impl ServerSettings {
                 "gpu_keep_warm_idle_window",
                 Value::Float(self.gpu_keep_warm_idle_window),
             ),
+            ("front_door", self.front_door.clone()),
         ])
     }
 }
diff --git a/native/crates/omlx-config/src/validate.rs b/native/crates/omlx-config/src/validate.rs
index 9960ffc..016caa6 100644
--- a/native/crates/omlx-config/src/validate.rs
+++ b/native/crates/omlx-config/src/validate.rs
@@ -203,6 +203,12 @@ impl Settings {
                 server.sse_keepalive_mode.py_str()
             ));
         }
+        if !matches!(server.front_door.as_str(), Some("python" | "native")) {
+            errors.push(format!(
+                "Invalid front_door: {} (must be one of ['python', 'native'])",
+                server.front_door.py_str()
+            ));
+        }
 
         size_check(
             &mut errors,
diff --git a/native/crates/omlx-web/tests/locale_paths.rs b/native/crates/omlx-web/tests/locale_paths.rs
index bedb232..37961fc 100644
--- a/native/crates/omlx-web/tests/locale_paths.rs
+++ b/native/crates/omlx-web/tests/locale_paths.rs
@@ -10,9 +10,9 @@ const PACKAGE: &str = concat!(
 fn languages_outside_i18n_fall_back_to_english() {
     let renderer = ShellRenderer::new(PACKAGE, StaticVersion::Fixed(1)).unwrap();
     let english = renderer.locale("en");
-    assert_eq!(english.len(), 2515);
+    assert_eq!(english.len(), 2519);
     assert_ne!(renderer.locale("de"), english);
-    assert_eq!(renderer.locale("de").len(), 2515);
+    assert_eq!(renderer.locale("de").len(), 2519);
     for language in ["xx", "../i18n/de", "de/../de", "/etc/passwd", ""] {
         assert_eq!(renderer.locale(language), english, "{language:?}");
     }
```

- [ ] **Step 8: Regenerate the goldens with their extractors**

Run, from the worktree root:

```bash
python -m tests.conformance.extract.settings
python -m tests.conformance.extract.web_shells
python -m tests.conformance.recorder > tests/conformance/goldens/http/openapi.json
git diff --stat -- tests/conformance/goldens
```

Expected: the three commands print nothing and exit 0; the stat ends with `4 files changed, 199 insertions(+), 188 deletions(-)` (`openapi.json`, `settings/files.jsonl`, `settings/sections.jsonl`, `web_shells/renders.jsonl`).

- [ ] **Step 9: Run the mirror tests**

Run (from `native/`): `CARGO_BUILD_JOBS=2 cargo test -p omlx-config -p omlx-web -p omlx-conform 2>&1 | grep -E "^test result" | grep -vc "^test result: ok"`
Expected: `0` (every test binary reports `ok`, including `golden_files`, `golden_sections`, `locale_paths` and `validate_front_door` with `2 passed`).

Run: `CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config -p omlx-web --all-targets -- -D warnings && cargo fmt --check -p omlx-config -p omlx-web`
Expected: exit 0.

Run (from the worktree root): `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_settings.py tests/conformance/test_extract_web_shells.py tests/conformance/test_recorder.py::test_openapi_snapshot_is_current -q`
Expected: `3 passed`.

- [ ] **Step 10: Lint the new test file**

Run: `black --check tests/test_front_door_setting.py && ruff check tests/test_front_door_setting.py`
Expected: `1 file would be left unchanged.` and `All checks passed!`

- [ ] **Step 11: Commit**

```bash
git add tests/test_front_door_setting.py tests/test_settings.py omlx/settings.py omlx/admin/routes.py omlx/server.py omlx/utils/gpu_power.py apps/omlx-web/omlx_web/templates/dashboard/_settings.html apps/omlx-web/omlx_web/static/js/dashboard.js apps/omlx-web/omlx_web/i18n native/crates/omlx-config native/crates/omlx-web/tests/locale_paths.rs tests/conformance/goldens
git commit -m "feat: add server.front_door setting and report the supervisor pid

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 7: Python worker mode and the exec

**Model:** opus
**Chain:** front-door
**Depends on:** 6

Design B1, B3 and R7, Python side. `omlx serve` stays the entry point the app and the CLI use. When `server.front_door == "native"` and the `omlx-server` binary is found (next to `sys.executable`, then on `PATH`), `serve_command` runs its normal start-up up to the point where it would bind (banner, settings load and CLI-override save, logging), then `os.execv`s the binary with: `--listen` for each HTTP host (`127.0.0.1` only when TLS is on, exactly as the Python server binds today), `--tls-listen`/`--tls-cert`/`--tls-key` when TLS is on, `--upstream-uds <base>/run/pyhost-<port>.sock`, `--log-level`, then `--` and this process's own command line (`sys.executable` plus `sys.orig_argv[1:]`) with `--worker --uds <sock> --supervisor-pid <pid>` appended. The pid survives `execv`, so the supervisor pid is the pid the app started. `<base>/run` is created with mode 0700 (the worker trusts the peer headers, so only this user may connect); a socket path longer than 103 bytes (macOS `sun_path` limit) or a missing binary prints a warning and the Python server runs as before.

In worker mode (`--worker`, which requires `--uds` and `--supervisor-pid`, all hidden from `--help`): a daemon thread reads stdin and calls `os._exit(1)` on EOF (the lifeline from Task 5); the banner, `Log directory:` line and CLI-override save are skipped (the parent did them before the exec); no TCP or TLS listener is bound; the app is served on the Unix socket (stale file removed first, socket chmod 0600) through `WorkerConfig`, whose `load()` wraps the app in `PeerScopeMiddleware` outermost; and `init_server` gets `supervisor_pid` (Task 6 wiring). `PeerScopeMiddleware` removes `x-omlx-peer`, `x-omlx-local`, `x-omlx-scheme` from `http` and `websocket` scopes and sets `scope["client"]`, `scope["server"]` (`(host, port)`, IPv6 brackets removed) and `scope["scheme"]` (`http`/`https`, or `ws`/`wss` for WebSockets); unparsable values leave the scope as it was.

`_front_door_command` reads `server.front_door` with `getattr(..., "python")` because `tests/test_cli.py` runs `serve_command` with `SimpleNamespace` settings that lack the field; everywhere else the attribute is read directly.

**Files:**
- Create: `omlx/worker/peer_scope.py`
- Modify: `omlx/cli.py`
- Test: `tests/test_worker_mode.py`

**Interfaces:**
- Consumes: `omlx.settings.ServerSettings.front_door` and `omlx.server.init_server(supervisor_pid=...)` (Task 6). The `omlx-server` command line of Task 5: `omlx-server [--listen A]... [--tls-listen A --tls-cert F --tls-key F] --upstream-uds S --log-level L -- COMMAND...`; the peer header wire format of Task 2 (`ip:port`, `[ipv6]:port`, `http`/`https`).
- Produces (used by Task 8):
  - `omlx.worker.peer_scope.PeerScopeMiddleware(app)` (ASGI3)
  - `omlx.worker.peer_scope.WorkerConfig(uvicorn.Config)` (same constructor as `uvicorn.Config`)
  - `omlx.cli._front_door_command(settings, http_hosts: list[str], bind_hosts: list[str]) -> list[str] | None`
  - `omlx.cli._watch_lifeline() -> None`
  - `omlx.cli._bind_worker_socket(uds: str, **options) -> tuple[WorkerConfig, list[socket.socket]]`
  - CLI: `omlx serve ... --worker --uds PATH --supervisor-pid PID`

- [ ] **Step 1: Write the failing tests**

Create `tests/test_worker_mode.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Worker mode: the Python server behind the native front door."""

import os
import socket
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from omlx import cli
from omlx.settings import GlobalSettings
from omlx.worker.peer_scope import PeerScopeMiddleware, WorkerConfig

ROOT = Path(__file__).resolve().parents[1]


async def _scope_after_middleware(scope):
    seen = {}

    async def app(scope, receive, send):
        seen.update(scope)

    await PeerScopeMiddleware(app)(scope, None, None)
    return seen


def _http_scope(headers, kind="http"):
    return {
        "type": kind,
        "scheme": "ws" if kind == "websocket" else "http",
        "client": None,
        "server": None,
        "headers": headers,
    }


@pytest.mark.asyncio
async def test_peer_headers_are_removed_from_the_scope():
    scope = await _scope_after_middleware(
        _http_scope(
            [
                (b"host", b"example.test"),
                (b"x-omlx-peer", b"192.0.2.7:51000"),
                (b"x-omlx-local", b"[::1]:8000"),
                (b"x-omlx-scheme", b"https"),
                (b"accept", b"*/*"),
            ]
        )
    )
    assert scope["client"] == ("192.0.2.7", 51000)
    assert scope["server"] == ("::1", 8000)
    assert scope["scheme"] == "https"
    assert scope["headers"] == [(b"host", b"example.test"), (b"accept", b"*/*")]


@pytest.mark.asyncio
async def test_websocket_scheme_follows_the_client_connection():
    for sent, expected in ((b"http", "ws"), (b"https", "wss")):
        scope = await _scope_after_middleware(
            _http_scope([(b"x-omlx-scheme", sent)], kind="websocket")
        )
        assert scope["scheme"] == expected


@pytest.mark.asyncio
async def test_unusable_peer_headers_leave_the_scope_alone():
    scope = await _scope_after_middleware(
        _http_scope(
            [
                (b"x-omlx-peer", b"nonsense"),
                (b"x-omlx-local", b"127.0.0.1:port"),
                (b"x-omlx-scheme", b"ftp"),
            ]
        )
    )
    assert (scope["client"], scope["server"], scope["scheme"]) == (None, None, "http")
    assert scope["headers"] == []


@pytest.mark.asyncio
async def test_lifespan_passes_through_unchanged():
    scope = {"type": "lifespan", "asgi": {"version": "3.0"}}
    assert await _scope_after_middleware(scope) == scope


def test_worker_config_puts_the_middleware_outermost(tmp_path):
    async def app(scope, receive, send):
        pass

    config = WorkerConfig(app, uds=str(tmp_path / "w.sock"), lifespan="off")
    config.load()
    assert isinstance(config.loaded_app, PeerScopeMiddleware)


def _settings(tmp_path, front_door="native"):
    settings = GlobalSettings(base_path=tmp_path / "base")
    settings.server.port = 8123
    settings.server.front_door = front_door
    return settings


@pytest.fixture
def interpreter(monkeypatch, tmp_path):
    """A fake interpreter directory holding an omlx-server binary, and an empty PATH."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "omlx-server").write_text("")
    monkeypatch.setattr(sys, "executable", str(bin_dir / "python"))
    monkeypatch.setattr(
        sys, "orig_argv", [str(bin_dir / "python"), "-m", "omlx.cli", "serve"]
    )
    monkeypatch.setenv("PATH", str(tmp_path / "empty"))
    monkeypatch.setattr(os, "getpid", lambda: 4242)
    return bin_dir


def test_front_door_command_is_none_for_the_python_front_door(tmp_path, interpreter):
    settings = _settings(tmp_path, front_door="python")
    assert cli._front_door_command(settings, ["127.0.0.1"], ["127.0.0.1"]) is None


def test_front_door_command_execs_the_supervisor(tmp_path, interpreter):
    settings = _settings(tmp_path)
    command = cli._front_door_command(settings, ["127.0.0.1", "::1"], ["127.0.0.1"])
    uds = str(tmp_path / "base" / "run" / "pyhost-8123.sock")
    assert command == [
        str(interpreter / "omlx-server"),
        "--listen",
        "127.0.0.1:8123",
        "--listen",
        "[::1]:8123",
        "--upstream-uds",
        uds,
        "--log-level",
        "info",
        "--",
        str(interpreter / "python"),
        "-m",
        "omlx.cli",
        "serve",
        "--worker",
        "--uds",
        uds,
        "--supervisor-pid",
        "4242",
    ]


def test_front_door_command_terminates_tls_in_the_front_door(tmp_path, interpreter):
    settings = _settings(tmp_path)
    settings.tls.enabled = True
    settings.tls.port = 8443
    settings.tls.cert_file = "~/certs/cert.pem"
    settings.tls.key_file = "/etc/omlx/key.pem"
    command = cli._front_door_command(settings, ["127.0.0.1"], ["0.0.0.0"])
    assert command[1:11] == [
        "--listen",
        "127.0.0.1:8123",
        "--tls-listen",
        "0.0.0.0:8443",
        "--tls-cert",
        str(Path("~/certs/cert.pem").expanduser()),
        "--tls-key",
        "/etc/omlx/key.pem",
        "--upstream-uds",
        str(tmp_path / "base" / "run" / "pyhost-8123.sock"),
    ]


def test_front_door_command_finds_the_binary_on_path(
    tmp_path, interpreter, monkeypatch
):
    (interpreter / "omlx-server").unlink()
    on_path = tmp_path / "tools"
    on_path.mkdir()
    binary = on_path / "omlx-server"
    binary.write_text("")
    binary.chmod(0o755)
    monkeypatch.setenv("PATH", str(on_path))
    command = cli._front_door_command(_settings(tmp_path), ["127.0.0.1"], [])
    assert command[0] == str(binary)


def test_a_missing_binary_falls_back_to_the_python_server(
    tmp_path, interpreter, capsys
):
    (interpreter / "omlx-server").unlink()
    assert cli._front_door_command(_settings(tmp_path), ["127.0.0.1"], []) is None
    assert capsys.readouterr().out == (
        "Warning: server.front_door is native but omlx-server is not installed "
        "(run `make native`); using the Python server\n"
    )


def test_a_socket_path_too_long_falls_back_to_the_python_server(
    tmp_path, interpreter, capsys
):
    settings = _settings(tmp_path)
    settings.base_path = tmp_path / ("b" * 120)
    uds = settings.base_path / "run" / "pyhost-8123.sock"
    assert cli._front_door_command(settings, ["127.0.0.1"], []) is None
    assert capsys.readouterr().out == (
        f"Warning: {uds} is too long for a Unix socket; using the Python server\n"
    )


def test_front_door_command_creates_a_private_run_directory(tmp_path, interpreter):
    settings = _settings(tmp_path)
    run_dir = tmp_path / "base" / "run"
    run_dir.mkdir(parents=True)
    run_dir.chmod(0o755)
    cli._front_door_command(settings, ["127.0.0.1"], [])
    assert stat.S_IMODE(run_dir.stat().st_mode) == 0o700


def test_worker_socket_is_private_and_replaces_a_stale_file(tmp_path):
    uds = tmp_path / "pyhost.sock"
    uds.write_text("left over from a crash")
    config, sockets = cli._bind_worker_socket(str(uds), log_level="warning")
    try:
        assert config.uds == str(uds)
        assert [s.family for s in sockets] == [socket.AF_UNIX]
        mode = uds.stat().st_mode
        assert stat.S_ISSOCK(mode)
        assert stat.S_IMODE(mode) == 0o600
    finally:
        for s in sockets:
            s.close()


def test_lifeline_eof_exits_the_worker():
    child = subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import threading\n"
            "from omlx.cli import _watch_lifeline\n"
            "_watch_lifeline()\n"
            "print('ready', flush=True)\n"
            "threading.Event().wait()\n",
        ],
        cwd=ROOT,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    assert child.stdout.readline() == "ready\n"
    child.stdin.close()
    assert child.wait(timeout=20) == 1


@pytest.mark.parametrize(
    "flags",
    [
        ["--worker"],
        ["--worker", "--uds", "/tmp/w.sock"],
        ["--worker", "--supervisor-pid", "1"],
    ],
)
def test_worker_needs_its_socket_and_supervisor(monkeypatch, capsys, flags):
    monkeypatch.setattr(sys, "argv", ["omlx", "serve", *flags])
    with pytest.raises(SystemExit) as exited:
        cli.main()
    assert exited.value.code == 2
    assert capsys.readouterr().err.endswith(
        "error: --worker requires --uds and --supervisor-pid\n"
    )
```

- [ ] **Step 2: Run them to verify they fail**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_worker_mode.py -q`
Expected: collection error `ModuleNotFoundError: No module named 'omlx.worker.peer_scope'`.

- [ ] **Step 3: Write the middleware**

Create `omlx/worker/peer_scope.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Restore the client connection of requests that arrive through the front door."""

from __future__ import annotations

import uvicorn

PEER_HEADER = b"x-omlx-peer"
LOCAL_HEADER = b"x-omlx-local"
SCHEME_HEADER = b"x-omlx-scheme"

_SCHEMES = {
    ("http", b"http"): "http",
    ("http", b"https"): "https",
    ("websocket", b"http"): "ws",
    ("websocket", b"https"): "wss",
}


def _address(value: bytes | None) -> tuple[str, int] | None:
    if value is None:
        return None
    host, _, port = value.decode("latin-1").rpartition(":")
    if not host or not port.isdigit():
        return None
    return host.removeprefix("[").removesuffix("]"), int(port)


class PeerScopeMiddleware:
    """ASGI middleware that moves the front door's peer headers into the scope.

    The front door accepts the client connection and reaches this process over
    a Unix socket, where the ASGI server knows neither address. On every
    request the front door replaces ``x-omlx-peer``, ``x-omlx-local`` and
    ``x-omlx-scheme`` with the facts of the connection it accepted. This
    middleware removes the three headers and sets ``scope["client"]``,
    ``scope["server"]`` and ``scope["scheme"]`` from them, so the application
    sees the request as if it had accepted the connection itself.
    """

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] not in ("http", "websocket"):
            await self.app(scope, receive, send)
            return
        found = {}
        headers = []
        for name, value in scope["headers"]:
            if name in (PEER_HEADER, LOCAL_HEADER, SCHEME_HEADER):
                found[name] = value
            else:
                headers.append((name, value))
        scope = {**scope, "headers": headers}
        peer = _address(found.get(PEER_HEADER))
        if peer is not None:
            scope["client"] = peer
        local = _address(found.get(LOCAL_HEADER))
        if local is not None:
            scope["server"] = local
        scheme = _SCHEMES.get((scope["type"], found.get(SCHEME_HEADER)))
        if scheme is not None:
            scope["scheme"] = scheme
        await self.app(scope, receive, send)


class WorkerConfig(uvicorn.Config):
    """uvicorn configuration for a worker behind the front door."""

    def load(self) -> None:
        super().load()
        # Outermost, so uvicorn's forwarded-header handling judges the real peer.
        self.loaded_app = PeerScopeMiddleware(self.loaded_app)
```

- [ ] **Step 4: Add worker mode and the exec to the CLI**

Save the following patch as `.superpowers/sdd/front-door/task7.patch` and run `git apply .superpowers/sdd/front-door/task7.patch` from the worktree root (if it does not apply cleanly, make the same edits by hand at the hunks shown):

```diff
diff --git a/omlx/cli.py b/omlx/cli.py
index 83f65ad..5a1b781 100644
--- a/omlx/cli.py
+++ b/omlx/cli.py
@@ -21,8 +21,10 @@ import errno
 import faulthandler
 import math
 import os
+import shutil
 import socket
 import sys
+import threading
 from pathlib import Path
 
 from ._version import __version__
@@ -196,6 +198,83 @@ def _is_local_address(host: str) -> bool:
     return True
 
 
+# The shortest sun_path of the supported systems (macOS), without its terminator.
+_UDS_PATH_LIMIT = 103
+
+
+def _front_door_command(settings, http_hosts, bind_hosts) -> list[str] | None:
+    """Build the command that hands this process over to the native front door.
+
+    Returns None when ``server.front_door`` is not ``native`` or the front door
+    cannot be used; the Python server then listens itself.
+    """
+    # tests/test_cli.py runs serve_command with SimpleNamespace settings without it.
+    if getattr(settings.server, "front_door", "python") != "native":
+        return None
+    from .integrations.base import bracket_host
+
+    binary = Path(sys.executable).with_name("omlx-server")
+    if not binary.is_file():
+        found = shutil.which("omlx-server")
+        if found is None:
+            print(
+                "Warning: server.front_door is native but omlx-server is not "
+                "installed (run `make native`); using the Python server"
+            )
+            return None
+        binary = Path(found)
+    run_dir = Path(settings.base_path) / "run"
+    uds = run_dir / f"pyhost-{settings.server.port}.sock"
+    if len(os.fsencode(uds)) > _UDS_PATH_LIMIT:
+        print(f"Warning: {uds} is too long for a Unix socket; using the Python server")
+        return None
+    # Only this user may reach the worker: it trusts the peer address it is told.
+    run_dir.mkdir(parents=True, exist_ok=True)
+    run_dir.chmod(0o700)
+
+    command = [str(binary)]
+    for h in http_hosts:
+        command += ["--listen", f"{bracket_host(h)}:{settings.server.port}"]
+    if settings.tls.enabled:
+        for h in bind_hosts:
+            command += ["--tls-listen", f"{bracket_host(h)}:{settings.tls.port}"]
+        command += [
+            "--tls-cert",
+            str(Path(settings.tls.cert_file).expanduser()),
+            "--tls-key",
+            str(Path(settings.tls.key_file).expanduser()),
+        ]
+    command += ["--upstream-uds", str(uds), "--log-level", settings.server.log_level]
+    command += ["--", sys.executable, *sys.orig_argv[1:]]
+    command += ["--worker", "--uds", str(uds), "--supervisor-pid", str(os.getpid())]
+    return command
+
+
+def _watch_lifeline() -> None:
+    """Exit as soon as stdin ends: the front door held its other end and is gone."""
+
+    def watch() -> None:
+        with contextlib.suppress(OSError):
+            while os.read(0, 4096):
+                pass
+        os._exit(1)
+
+    threading.Thread(target=watch, name="omlx-lifeline", daemon=True).start()
+
+
+def _bind_worker_socket(uds: str, **options):
+    """Bind the Unix socket on which a worker serves the front door."""
+    from .worker.peer_scope import WorkerConfig
+
+    with contextlib.suppress(FileNotFoundError):
+        os.unlink(uds)
+    config = WorkerConfig("omlx.server:app", uds=uds, **options)
+    sock = config.bind_socket()
+    # uvicorn opens the socket to every local user; see _front_door_command.
+    os.chmod(uds, 0o600)
+    return config, [sock]
+
+
 def _with_https_listener(http_config, https_config, https_sockets):
     import uvicorn
 
@@ -249,20 +328,27 @@ def serve_command(args):
 
     process_title.set_process_title()
 
+    # A worker serves the native front door, which started it from the same
+    # command line after the steps up to the bind below ran once already.
+    worker = getattr(args, "worker", False)
+    if worker:
+        _watch_lifeline()
+
     try:
         from ._build_info import build_number
     except ImportError:
         build_number = None
 
-    # Print version banner
-    print("\033[33moMLX - LLM inference, optimized for your Mac\033[0m")
-    print("\033[33m├─ https://github.com/jundot/omlx\033[0m")
-    if build_number:
-        print(f"\033[33m├─ Version: {__version__}\033[0m")
-        print(f"\033[33m└─ Build: {build_number}\033[0m")
-    else:
-        print(f"\033[33m└─ Version: {__version__}\033[0m")
-    print()
+    if not worker:
+        # Print version banner
+        print("\033[33moMLX - LLM inference, optimized for your Mac\033[0m")
+        print("\033[33m├─ https://github.com/jundot/omlx\033[0m")
+        if build_number:
+            print(f"\033[33m├─ Version: {__version__}\033[0m")
+            print(f"\033[33m└─ Build: {build_number}\033[0m")
+        else:
+            print(f"\033[33m└─ Version: {__version__}\033[0m")
+        print()
 
     # Initialize global settings first (to get log_level from file if not specified)
     settings = init_settings(base_path=args.base_path, cli_args=args)
@@ -360,7 +446,7 @@ def serve_command(args):
 
     # Save CLI args to settings.json if non-default values provided
     saved_overrides: list[str] = []
-    if _has_cli_overrides(args):
+    if not worker and _has_cli_overrides(args):
         try:
             saved_overrides = settings.save_cli_overrides(args)
             print("Saved CLI arguments to settings.json")
@@ -375,7 +461,8 @@ def serve_command(args):
         include_request_id=True,
         retention_days=settings.logging.retention_days,
     )
-    print(f"Log directory: {log_dir}")
+    if not worker:
+        print(f"Log directory: {log_dir}")
     for change in saved_overrides:
         logging.getLogger("omlx.cli").info(
             "CLI flag changed a saved setting, it also applies to future runs: %s",
@@ -393,13 +480,21 @@ def serve_command(args):
     # normal startup runs ASGI lifespan before binding host/port, which means
     # pinned models can be preloaded before a port conflict is detected.
     bind_hosts = [h.strip() for h in settings.server.host.split(",") if h.strip()]
+    if worker:
+        # The front door owns the client addresses and announces them itself.
+        bind_hosts = []
     # A secondary address such as a VPN IP can be missing until its link is up.
     for h in bind_hosts[1:]:
         if not _is_local_address(h):
             print(f"Warning: skipping {h}, it is not assigned to any local interface")
             bind_hosts.remove(h)
-    tls_enabled = settings.tls.enabled
+    tls_enabled = settings.tls.enabled and not worker
     http_hosts = ["127.0.0.1"] if tls_enabled else bind_hosts
+    if not worker:
+        front_door = _front_door_command(settings, http_hosts, bind_hosts)
+        if front_door:
+            sys.stdout.flush()
+            os.execv(front_door[0], front_door)
     for h in http_hosts:
         print(f"Binding server at http://{bracket_host(h)}:{settings.server.port}")
     # uvicorn does not support "trace" — map to "debug" for its internal logging
@@ -431,7 +526,15 @@ def serve_command(args):
             sockets.append(extra_cfg.bind_socket())
         return config, sockets
 
-    uvicorn_config, serve_sockets = bind_listener(http_hosts, settings.server.port)
+    if worker:
+        uvicorn_config, serve_sockets = _bind_worker_socket(
+            args.uds,
+            log_level=uvicorn_level,
+            access_log=show_access_log,
+            timeout_graceful_shutdown=GRACEFUL_SHUTDOWN_TIMEOUT_S,
+        )
+    else:
+        uvicorn_config, serve_sockets = bind_listener(http_hosts, settings.server.port)
     https_config, https_sockets = None, []
     if tls_enabled:
         for h in bind_hosts:
@@ -544,6 +647,7 @@ def serve_command(args):
             scheduler_config=scheduler_config,
             api_key=settings.auth.api_key,
             global_settings=settings,
+            supervisor_pid=args.supervisor_pid if worker else None,
         )
         latest_transformers(settings.base_path).finish_boot()
 
@@ -1501,6 +1605,13 @@ Example directory structure:
         help="Serve the inference and admin APIs without the web UI. "
         "Not saved to settings; same as OMLX_HEADLESS=1",
     )
+    # Worker mode is how the native front door starts this server; `omlx serve`
+    # adds these flags itself when server.front_door is native.
+    serve_parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
+    serve_parser.add_argument("--uds", type=str, default=None, help=argparse.SUPPRESS)
+    serve_parser.add_argument(
+        "--supervisor-pid", type=int, default=None, help=argparse.SUPPRESS
+    )
 
     # Launch command
     launch_parser = subparsers.add_parser(
@@ -1751,6 +1862,8 @@ Example directory structure:
                     "--memory-guard off cannot be combined with "
                     "--memory-guard-gb (a custom ceiling needs the guard on)"
                 )
+            if args.worker and (args.uds is None or args.supervisor_pid is None):
+                parser.error("--worker requires --uds and --supervisor-pid")
             serve_command(args)
         elif args.command in {"start", "stop", "restart"}:
             sys.exit(lifecycle_command(args))
```

- [ ] **Step 5: Run the tests**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_worker_mode.py -q`
Expected: `17 passed`.

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_worker_mode.py tests/test_cli.py -q`
Expected: `124 passed`.

- [ ] **Step 6: Lint**

Run: `black --check omlx/worker/peer_scope.py tests/test_worker_mode.py && ruff check omlx/worker/peer_scope.py tests/test_worker_mode.py`
Expected: `2 files would be left unchanged.` and `All checks passed!`

Run: `ruff check omlx/cli.py 2>&1 | grep -c -- '-->'`
Expected: `5` (the same five findings as at the base commit; the change adds none).

- [ ] **Step 7: Commit**

```bash
git add omlx/worker/peer_scope.py omlx/cli.py tests/test_worker_mode.py
git commit -m "feat: run the Python server as a worker behind the native front door

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 8: Through-front-door pytest plugin

**Model:** sonnet
**Chain:** front-door
**Depends on:** 5, 7

Design R2 and section 11: the existing HTTP tests are the gate for every route that is still Python. The plugin keeps the application under test inside the pytest process, so monkeypatches and mocks apply: a uvicorn server on a daemon thread serves a dispatcher ASGI app on a Unix socket, wrapped by Task 7's `WorkerConfig` (so `PeerScopeMiddleware` runs exactly as in production), and one `omlx-server` process per session (no worker command; Task 5) listens on `127.0.0.1:0` and forwards to that socket. The plugin patches `starlette.testclient.TestClient.__init__` (the class `fastapi.testclient` re-exports) so every client created during the session gets a transport that (1) makes that client's app and `app_state` the dispatcher's current target, (2) rewrites the request URL to the front door's address and sets `Host` to it, as a real client's would, and (3) sends the request with an `HTTPTransport` of the httpx flavour `TestClient` itself uses (`starlette.testclient.httpx`; that is `httpx2` with Starlette 1.10). Requests therefore travel TCP, the front door, the Unix socket and the middleware. The `Host` rewrite matters: with `Host: testserver` and a real server address, `is_local_origin` (`omlx/admin/auth.py`) would see a foreign host and seven MCP tests would answer 401.

Documented exclusions (at most 5 allowed by E1) live in `EXCLUDED` and are marked `xfail(strict=True)` only when `--front-door` is given, so an exclusion that starts passing fails the run. There is one: `tests/test_api_auth.py::TestApiKeyLockout::test_key_endpoints_share_one_budget` expects HTTP key failures to share a lockout budget with a WebSocket check made for the fake host `testclient`; through the front door the HTTP peer is `127.0.0.1`, which the lockout treats as this machine and never budgets.

**Files:**
- Create: `tests/conformance/via_front_door.py`
- Test: `tests/test_front_door_plugin.py`

**Interfaces:**
- Consumes: `omlx.worker.peer_scope.WorkerConfig` (Task 7); the binary `native/target/debug/omlx-server` (built from Task 5; it prints `Starting server at http://127.0.0.1:<port>` once the socket answers `GET /health`, and exits 0 on SIGTERM when it has no worker command).
- Produces (used by Task 9): pytest plugin module `tests.conformance.via_front_door`, enabled with `-p tests.conformance.via_front_door --front-door <path to omlx-server>`; without `--front-door` it does nothing. `EXCLUDED: dict[str, str]` (node id to reason).

- [ ] **Step 1: Build the binary the tests use**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo build -p omlx-server && ls -l target/debug/omlx-server`
Expected: `Finished \`dev\` profile`, and the file exists.

- [ ] **Step 2: Write the failing self-test**

Create `tests/test_front_door_plugin.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The via_front_door plugin sends TestClient traffic through a real omlx-server."""

import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "native" / "target" / "debug" / "omlx-server"

INNER = """
from fastapi import FastAPI, Request
from fastapi.responses import StreamingResponse
from fastapi.testclient import TestClient

import omlx

app = FastAPI()


@app.get("/whoami")
async def whoami(request: Request):
    return {
        "client": request.client.host,
        "url": str(request.url),
        "forged": request.headers.get("x-omlx-peer"),
        "patched": getattr(omlx, "front_door_probe", None),
    }


@app.get("/_engine/v1/hello")
async def engine():
    return {"reached": True}


@app.get("/stream")
async def stream():
    async def chunks():
        for word in ("one", "two"):
            yield f"data: {word}\\n\\n"

    return StreamingResponse(chunks(), media_type="text/event-stream")


def test_requests_cross_the_front_door(monkeypatch):
    monkeypatch.setattr(omlx, "front_door_probe", "in-process", raising=False)
    client = TestClient(app)
    seen = client.get("/whoami", headers={"x-omlx-peer": "10.0.0.1:1"}).json()
    assert seen["client"] == "127.0.0.1"
    assert seen["url"].startswith("http://127.0.0.1:")
    assert seen["forged"] is None
    assert seen["patched"] == "in-process"
    assert client.get("/_engine/v1/hello").status_code == 404


def test_streams_arrive_whole():
    with TestClient(app).stream("GET", "/stream") as response:
        assert response.headers["content-type"] == "text/event-stream; charset=utf-8"
        assert "".join(response.iter_text()) == "data: one\\n\\ndata: two\\n\\n"
"""


def test_testclient_requests_go_through_the_binary(tmp_path):
    if not BINARY.is_file():
        pytest.skip("build it first: cd native && cargo build -p omlx-server")
    tests = tmp_path / "tests"
    tests.mkdir()
    (tests / "test_inner.py").write_text(INNER)
    result = subprocess.run(
        [
            sys.executable,
            "-m",
            "pytest",
            "-p",
            "no:cacheprovider",
            "-q",
            "-p",
            "tests.conformance.via_front_door",
            "--front-door",
            str(BINARY),
            "--rootdir",
            str(tmp_path),
            str(tests / "test_inner.py"),
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert "2 passed" in result.stdout, result.stdout
```

- [ ] **Step 3: Run it to verify it fails**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_plugin.py -q`
Expected: `1 failed`; the inner run's output in the assertion message contains `ModuleNotFoundError: No module named 'tests.conformance.via_front_door'`.

- [ ] **Step 4: Write the plugin**

Create `tests/conformance/via_front_door.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Run TestClient-based suites through the native front door.

Load with ``-p tests.conformance.via_front_door --front-door <omlx-server>``.
The application under test stays in the pytest process: a uvicorn server in a
thread serves it on a Unix socket, so monkeypatches and mocks still apply.
Only ``omlx-server`` runs as a separate process, and every TestClient request
travels client -> TCP -> omlx-server -> Unix socket -> application. The Host
header names the front door, as a real client's would, so the URL the
application sees agrees with the server address the front door reports.
"""

from __future__ import annotations

import subprocess
import tempfile
import threading
from pathlib import Path

import pytest
import uvicorn
from starlette import testclient
from starlette.testclient import TestClient

from omlx.worker.peer_scope import WorkerConfig

_STARTED = "Starting server at http://"
# The httpx flavour TestClient is built on (httpx2 for current Starlette).
httpx = testclient.httpx


# Tests that depend on a fact the front door changes on purpose: the peer address.
EXCLUDED = {
    "tests/test_api_auth.py::TestApiKeyLockout::test_key_endpoints_share_one_budget": (
        "expects HTTP failures to share the lockout budget of the fake TestClient "
        "host 'testclient'; through the front door the peer is 127.0.0.1, a "
        "loopback client the lockout never budgets"
    ),
}


def pytest_addoption(parser):
    parser.addoption(
        "--front-door",
        metavar="BINARY",
        default=None,
        help="send every TestClient request through this omlx-server binary",
    )


def pytest_collection_modifyitems(config, items):
    if config.getoption("--front-door") is None:
        return
    for item in items:
        reason = EXCLUDED.get(item.nodeid)
        if reason is not None:
            item.add_marker(pytest.mark.xfail(reason=reason, strict=True))


class _Dispatcher:
    """ASGI app that hands each request to the app of the TestClient that sent it."""

    def __init__(self):
        self.app = None
        self.state = {}

    async def __call__(self, scope, receive, send):
        if self.app is None:
            await send({"type": "http.response.start", "status": 503, "headers": []})
            await send({"type": "http.response.body", "body": b""})
            return
        scope = {**scope, "state": self.state.copy()}
        await self.app(scope, receive, send)


class _FrontDoorTransport(httpx.BaseTransport):
    """Sends a TestClient's requests to the front door instead of into the app."""

    def __init__(self, client: TestClient, door: _FrontDoor):
        self._client = client
        self._door = door

    def handle_request(self, request: httpx.Request) -> httpx.Response:
        self._door.dispatcher.app = self._client.app
        self._door.dispatcher.state = self._client.app_state
        request.url = request.url.copy_with(
            scheme="http", host=self._door.host, port=self._door.port
        )
        request.headers["host"] = request.url.netloc.decode("ascii")
        return self._door.transport.handle_request(request)

    def close(self) -> None:
        pass


class _FrontDoor:
    """The uvicorn thread and the omlx-server process of one pytest session."""

    def __init__(self, binary: str):
        self._directory = tempfile.TemporaryDirectory(prefix="omlx-fd-")
        socket = str(Path(self._directory.name) / "pyhost.sock")
        self.dispatcher = _Dispatcher()
        config = WorkerConfig(
            self.dispatcher, uds=socket, lifespan="off", log_level="warning"
        )
        self._server = uvicorn.Server(config)
        self._thread = threading.Thread(
            target=self._server.run, name="omlx-fd-pyhost", daemon=True
        )
        self._thread.start()
        self._process = subprocess.Popen(
            [binary, "--listen", "127.0.0.1:0", "--upstream-uds", socket],
            stdout=subprocess.PIPE,
            text=True,
        )
        for line in self._process.stdout:
            if line.startswith(_STARTED):
                address = line.removeprefix(_STARTED).strip()
                break
        else:
            raise RuntimeError(f"{binary} exited with {self._process.wait()}")
        self.host, port = address.rsplit(":", 1)
        self.port = int(port)
        self.transport = httpx.HTTPTransport()

    def close(self) -> None:
        self.transport.close()
        self._process.terminate()
        self._process.wait()
        self._server.should_exit = True
        self._thread.join()
        self._directory.cleanup()


@pytest.fixture(scope="session", autouse=True)
def _front_door(request):
    binary = request.config.getoption("--front-door")
    if binary is None:
        yield None
        return
    door = _FrontDoor(binary)
    original = TestClient.__init__

    def init(self, *args, **kwargs):
        original(self, *args, **kwargs)
        self._transport = _FrontDoorTransport(self, door)

    TestClient.__init__ = init
    try:
        yield door
    finally:
        TestClient.__init__ = original
        door.close()
```

- [ ] **Step 5: Run the self-test**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/test_front_door_plugin.py -q`
Expected: `1 passed`.

- [ ] **Step 6: Run the four R2 files directly and through the front door**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py 2>&1 | grep -E 'passed|failed'`
Expected: `288 passed, 3 skipped`.

Run: `python -m pytest -p no:cacheprovider -n 0 -q -p tests.conformance.via_front_door --front-door native/target/debug/omlx-server tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py 2>&1 | grep -E 'passed|failed'`
Expected: `287 passed, 3 skipped, 1 xfailed`.

- [ ] **Step 7: Lint**

Run: `black --check tests/conformance/via_front_door.py tests/test_front_door_plugin.py && ruff check tests/conformance/via_front_door.py tests/test_front_door_plugin.py`
Expected: `2 files would be left unchanged.` and `All checks passed!`

- [ ] **Step 8: Commit**

```bash
git add tests/conformance/via_front_door.py tests/test_front_door_plugin.py
git commit -m "test: add pytest plugin that runs TestClient suites through the front door

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 9: Exit check

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8 (runs after all tracks are merged)

Runs the exit criteria of track A from `.superpowers/tracks.md`: E1 (the four files of R2 pass through the front door as they pass directly, at most 5 documented exclusions) and the abort path of E3 (a client closing mid-stream closes the upstream connection). The E3 latency numbers need a real engine and belong to track F; the live check below records the `kill -9` timing as information. Results go to `.superpowers/sdd/front-door/exit.md` (git-excluded); nothing is committed unless a step fails and the fix belongs to an earlier task, in which case fix it there with a `fix:` commit and rerun this task.

**Files:**
- Create: `.superpowers/sdd/front-door/e2e.sh` (scratch, not committed)
- Create: `.superpowers/sdd/front-door/exit.md` (scratch, not committed)

**Interfaces:**
- Consumes: everything Tasks 1 to 8 produce; the `omlx-server` CLI and output lines (Task 5); `omlx serve` with `server.front_door = "native"` (Tasks 6, 7); the plugin `tests.conformance.via_front_door` (Task 8).
- Produces: the exit record.

- [ ] **Step 1: Rust crate is clean and green**

Run: `cd native && cargo fmt -p omlx-server --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-server --all-targets -- -D warnings && CARGO_BUILD_JOBS=2 cargo test -p omlx-server 2>&1 | grep 'test result'`
Expected: no fmt output, no clippy warnings, and the result lines `10 passed` (lib), `0 passed` (bin), `9 passed` (proxy), `6 passed` (supervisor), `4 passed` (tunnel), `0 passed` (doc), all with `0 failed`.

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config -p omlx-web -p omlx-conform 2>&1 | grep -E "^test result" | grep -vc "^test result: ok"`
Expected: `0` (the Task 6 mirror of `server.front_door` in the merged control-plane crates stays green).

Run: `grep -rn 'unsafe' native/crates/omlx-server/src`
Expected: exactly one hit, in `supervisor.rs` (`unsafe { signal::signal(signal, SigHandler::SigDfl) }`).

- [ ] **Step 2: Track-owned Python tests**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/test_front_door_routes.py tests/test_front_door_setting.py tests/test_worker_mode.py tests/test_front_door_plugin.py 2>&1 | grep -E 'passed|failed'`
Expected: `28 passed` (2 + 8 + 17 + 1). `tests/test_front_door_plugin.py` needs `native/target/debug/omlx-server`, which Step 1 built.

- [ ] **Step 3: E1**

Run directly:

```bash
python -m pytest -p no:cacheprovider -n 0 -q tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py 2>&1 | grep -E 'passed|failed'
```

Expected: `288 passed, 3 skipped`.

Run through the front door:

```bash
python -m pytest -p no:cacheprovider -n 0 -q -rx -p tests.conformance.via_front_door --front-door native/target/debug/omlx-server tests/integration/test_server_endpoints.py tests/test_sse_keepalive.py tests/test_api_auth.py tests/test_server_queue_full_handler.py 2>&1 | grep -E 'XFAIL|passed|failed'
```

Expected: one line `XFAIL tests/test_api_auth.py::TestApiKeyLockout::test_key_endpoints_share_one_budget - expects HTTP failures ...` and `287 passed, 3 skipped, 1 xfailed`. E1 holds: every test that passes directly passes through the front door except one documented exclusion (limit 5). If other tracks' merges changed these files, the direct and the through counts must still differ only by the `EXCLUDED` entries.

- [ ] **Step 4: Abort path of E3**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-server --test proxy closing_ 2>&1 | grep 'test result'`
Expected: `test result: ok. 2 passed; 0 failed` (`closing_the_client_mid_stream_closes_the_host_connection`, `closing_the_client_before_the_answer_closes_the_host_connection`).

- [ ] **Step 5: Live check of `omlx serve` behind the native front door**

Build the release binary: `cd native && CARGO_BUILD_JOBS=2 cargo build --release -p omlx-server`.

Create `.superpowers/sdd/front-door/e2e.sh` with this content and run `bash .superpowers/sdd/front-door/e2e.sh` from the worktree root with the reference environment active (`HF_HUB_OFFLINE=1` keeps the server from reaching huggingface.co, which is blocked here):

```bash
#!/usr/bin/env bash
# Live check: omlx serve behind the native front door. Run from the worktree root.
set -u
export HF_HUB_OFFLINE=1
base=$(mktemp -d)
echo '{"server": {"front_door": "native"}}' > "$base/settings.json"
export PATH="$PWD/native/target/release:$PATH"
python -m omlx.cli serve --base-path "$base" --port 18433 > "$base/out.txt" 2>&1 &
door=$!
for _ in $(seq 600); do grep -q 'Starting server at http://127.0.0.1:18433' "$base/out.txt" && break; sleep 0.1; done
grep -E '^(Binding|Starting) server' "$base/out.txt"
echo "front door: $(cat /proc/$door/comm)"
worker=$(pgrep -P "$door")
echo "health pid is front door: $(curl -s 127.0.0.1:18433/health | python -c 'import json,sys; print(json.load(sys.stdin)["pid"])' | grep -qx "$door" && echo yes || echo no)"
echo "engine path: $(curl -s -o /dev/null -w '%{http_code}' 127.0.0.1:18433/_engine/v1/hello)"
echo "socket mode: $(stat -c %a "$base/run/pyhost-18433.sock"), run dir mode: $(stat -c %a "$base/run")"
start=$(date +%s%N)
kill -9 "$door"
while kill -0 "$worker" 2>/dev/null && ! grep -q '^State:.*Z' "/proc/$worker/status" 2>/dev/null; do sleep 0.01; done
echo "worker gone after kill -9: $(( ($(date +%s%N) - start) / 1000000 )) ms"
python -m omlx.cli serve --base-path "$base" --port 18433 > "$base/out2.txt" 2>&1 &
door=$!
for _ in $(seq 600); do grep -q 'Starting server at' "$base/out2.txt" && break; sleep 0.1; done
kill -TERM "$door"
wait "$door"
echo "exit code after SIGTERM: $?"
```

Expected output (the ms value varies; the `Killed` line is bash reporting the `kill -9`):

```
Binding server at http://127.0.0.1:18433
Starting server at http://127.0.0.1:18433
front door: omlx-server
health pid is front door: yes
engine path: 404
socket mode: 600, run dir mode: 700
... Killed                  python -m omlx.cli serve --base-path "$base" --port 18433 > "$base/out.txt" 2>&1
worker gone after kill -9: <under 2000> ms
exit code after SIGTERM: 143
```

`exit code after SIGTERM: 143` matches the Python server without a front door: uvicorn re-raises SIGTERM after its graceful shutdown, and the front door exits the way its worker did. On this machine the `kill -9` value measured between 2 and 87 ms over three runs.

- [ ] **Step 6: The rest of the Python suite is unchanged**

Run the default suite on this commit and on the commit the track branched from, and compare the failing node ids (some tests fail on Linux at the base already; this track must add none):

```bash
base=$(git merge-base HEAD 8762f70)
ref=$(mktemp -d)
git archive "$base" | tar -x -C "$ref"
python -m pytest -p no:cacheprovider -n 4 -q tests apps/omlx-web/tests 2>&1 | grep -E '^(FAILED|ERROR) ' | sed 's/ - .*//' | sort > .superpowers/sdd/front-door/failing-head.txt
(cd "$ref" && python -m pytest -p no:cacheprovider -n 4 -q tests apps/omlx-web/tests 2>&1 | grep -E '^(FAILED|ERROR) ' | sed 's/ - .*//' | sort) > .superpowers/sdd/front-door/failing-base.txt
comm -23 .superpowers/sdd/front-door/failing-head.txt .superpowers/sdd/front-door/failing-base.txt
```

Expected: the last command prints nothing (no test fails here that passes at the base). During planning, at `8762f70` with Tasks 1 to 8 applied, the lists held 917 (head) and 923 (base) node ids and the difference was empty. Each run takes tens of minutes on this machine.

- [ ] **Step 7: Record the result**

Write `.superpowers/sdd/front-door/exit.md` with: the commit hash tested (`git rev-parse HEAD`), the outputs of Steps 1 to 6, the E1 counts (direct `288 passed, 3 skipped`; through `287 passed, 3 skipped, 1 xfailed`; exclusions 1 of 5 with the reason from `EXCLUDED`), and the `kill -9` timing. Do not commit it.
