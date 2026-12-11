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

### Task 1: Route ownership table

**Model:** sonnet
**Chain:** front-door
**Depends on:** none

Design B3 makes ownership a table: every public route has a `RouteRule` with a default `Owner`. In this deliverable every rule is `Owner::Python`; later phases flip groups. The table is generated from the live FastAPI app so it cannot drift: a pytest asserts the committed file equals the rendering of `omlx.server.app.routes`, in Starlette's match order (first match wins). Paths without a rule (the opt-in cluster routers, 404s) also go to Python.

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
import re
from pathlib import Path

import pytest
from fastapi.routing import _IncludedRouter
from starlette.routing import Route, WebSocketRoute

TABLE = (
    Path(__file__).resolve().parents[1] / "native/crates/omlx-server/src/route_table.rs"
)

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


def test_every_python_route_has_a_rule():
    table = set(RULE.findall(TABLE.read_text()))
    assert set(python_routes()) <= table


@pytest.mark.skipif(
    importlib.util.find_spec("mlx_audio") is None
    or importlib.util.find_spec("omlx_web") is None,
    reason="the table also lists the optional audio and web UI routes",
)
def test_table_is_the_rendered_python_routes():
    assert TABLE.read_text() == render(python_routes())


if __name__ == "__main__":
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

and its first rules are `r(Method::GET, "/openapi.json", G::Docs)`, `r(Method::HEAD, "/openapi.json", G::Docs)`. If the hash differs, the Python app on this branch has different routes than at `eb928ec`; then the line count and rule count differ too and the `builtin_table_lists_the_python_surface` assertion `161` must be changed to the new count. Do not edit the generated file by hand.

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

Create `native/crates/omlx-server/src/headers.rs`. The `#[cfg(test)] mod tests` block at the end is the test step; write it first and the functions above it second, or both at once, as long as the tests below are present verbatim:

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
