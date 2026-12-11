# Integration (Track F) Implementation Plan
DRAFT - tasks being written

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Join the merged tracks A to E into one checked product: the EWP v1 router mounted under `/_engine/v1` on the worker socket, the exit gates E7, E2 and E3 run against a real `omlx serve` with the tiny model behind a real `omlx-server`, every OpenAPI operation owned in the route table, the official `openai` and `@anthropic-ai/sdk` clients driven through the front door, a native README, and the crate manifests cleaned of unused dependencies.

**Architecture:** Worker mode serves `omlx.server.create_worker_app()`, a plain ASGI dispatcher that sends `/_engine` and `/_engine/...` to a FastAPI app holding `create_ewp_router(..., resolve_sampling=ewp_sampling)` and everything else (including the lifespan) to the unchanged `omlx.server.app`; without `--worker` nothing changes. A test helper (`tests/conformance/live.py`) starts real `python -m omlx.cli serve` processes in temporary base directories with the tiny model, one direct and one with `server.front_door = "native"` (which execs `omlx-server`, which starts the worker), polls `/health`, finds the worker pid through EWP `hello`, and tears everything down by pid. The gates are pytest modules under `tests/conformance/test_integration_*.py` that use the helper and the native binaries built by `tests/conformance/native_bin.py`; E3 runs the servers under a probe launcher that records when the app receives `http.disconnect`. The official clients run under node from a pinned `package-lock.json`.

**Tech Stack:** Python 3.12.3 reference env (uvicorn 0.56.0, starlette 1.10.0, fastapi 0.166.0, httpx 0.29.0, pytest 9.1.1); Rust 1.97 workspace (`omlx-server`, `omlx-conform`); node v22.23.5 with npm 10.9.9, TypeScript run by node's built-in type stripping, `openai` and `@anthropic-ai/sdk` pinned in `tests/conformance/sdk/package-lock.json`.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (sections 7, 8 B2 to B4, 10, 10.1 R3, R7, R10, 11) and the Track F definition at the end of `.superpowers/tracks.md`.

## Global Constraints

Repository and machine rules (from `.superpowers/tracks.md`), binding on every task:

- Machine: Linux x86_64, 4 cores, 15 GB RAM. Rust 1.97, edition 2024; node v22.23.5, npm 10.9.9.
- Python reference env: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12.3). `omlx` is not installed in it: run Python from the worktree root so `import omlx` resolves to the worktree.
- Pytest: from the worktree root, `python -m pytest -p no:cacheprovider -n 0 <files>`. Every pytest run prints `nanobind: leaked ...` lines at interpreter exit and `[agent-proxy]` lines about `openaipublic.blob.core.windows.net`; both are pre-existing noise, so the expected output below is always filtered with `grep -E` for the result line.
- Cargo: from `<worktree>/native`, always with `CARGO_BUILD_JOBS=2`. Commands are written as `cd native && CARGO_BUILD_JOBS=2 cargo ...`.
- huggingface.co is blocked; never download a model or tokenizer. Live servers get `HF_HUB_OFFLINE=1` in their environment. Do not probe other hosts. Use Context7 (find it with ToolSearch) for package APIs you have not used in this repository.
- The Python packages `openai` and `anthropic` are not installed in the reference environment and are not project dependencies: the official-client checks of this track (design D5, scope item 7) run only under node, with the TypeScript `openai` and `@anthropic-ai/sdk` packages pinned by a committed `tests/conformance/sdk/package-lock.json`, installed with `npm ci` into `tests/conformance/sdk/node_modules` (ignored by `tests/conformance/sdk/.gitignore`), never globally.
- A test that needs cargo or node skips with a stated reason when the tool is not installed and fails when the tool is there and a step fails (the pattern of `tests/conformance/native_bin.py`).
- Apache-2.0 SPDX header (`# SPDX-License-Identifier: Apache-2.0`, `// SPDX-License-Identifier: Apache-2.0`) on every new source file. JSON files carry none.
- No TODO or FIXME, no commented-out code, no debug prints. Comments only for non-obvious invariants, one or two lines, ASCII punctuation. Docstrings only on public items.
- Tests assert exact observable values. No sleep-based waits where an event can be awaited; readiness is polled on `/health`.
- Tests leave the test process as they found it: no changed module globals, environment or logging state; every server runs in a child process and is torn down by pid; temporary directories are removed; no process, socket or file is left behind.
- Do not skip, loosen or delete existing tests. Do not reformat lines you did not change (`omlx/server.py` and `omlx/cli.py` are not `ruff format` clean at the base; format only what you add).
- No `OMLX_*` environment variable that switches behaviour. Worker mode is selected by the CLI flags of track A, never by environment.
- Rust: `cargo fmt` clean, `cargo clippy --all-targets -- -D warnings` clean. Never `git add native/Cargo.lock`: the orchestrator refreshes it after merging.
- Commits: messages follow the repository style `<type>: <subject>`; the implementer ends each message with the attribution trailer lines of its own session, after a blank line.

Owned paths (touch nothing else; `.superpowers/` is git-excluded scratch):

- `omlx/server.py`: one insertion after the function `get_sampling_params` (Task 1). `omlx/cli.py`: one statement in the function `_bind_worker_socket` (Task 1).
- New files under `tests/conformance/`: `test_integration_*.py`, `live.py`, `probe_serve.py`, and `tests/conformance/sdk/**` (including its own `.gitignore`).
- `docs/native/README.md`, one negation line in `.gitignore`, the `conformance` target in `Makefile`.
- The `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]` lists of `native/Cargo.toml` and `native/crates/*/Cargo.toml` (cleanup only, Task 9).

Merge facts this plan relies on (state of `claude/native-rewrite` at `31615f3`, which includes the second front-door fix wave; the plan was replayed on it):

- `omlx/worker/ewp_host.py`: `create_ewp_router(get_pool: Callable[[], EnginePool], keepalive_seconds: float = ..., resolve_sampling: Callable[[str, dict[str, Any]], dict[str, Any]] | None = None) -> APIRouter`, prefix `/_engine/v1`, `include_in_schema=False`. `hello` answers `{"ewp": 1, "host": "python", "pid": os.getpid(), "mlx": mx.__version__, "families": ["*"], "capabilities": [...]}`.
- `omlx serve --worker --uds PATH --supervisor-pid PID` serves on the Unix socket through `omlx.worker.peer_scope.WorkerConfig`, bound by `omlx.cli._bind_worker_socket(uds, **options) -> (config, sockets)`. With `server.front_door = "native"`, `omlx serve` execs `omlx-server` (same pid), found next to `sys.executable` first and on `PATH` second; the worker socket is `<base>/run/pyhost-<port>.sock`. Since the second fix wave the front door may have a second child, a hidden reaper that kills the worker's process group when the front door disappears; process-tree checks in this plan therefore collect every child of the front door instead of assuming one.
- `omlx-server` prints `Binding server at http://ADDR` and `Starting server at http://ADDR`, answers 404 to any client path under `/_engine`, forwards every other path to the worker.
- `omlx-conform ewp --uds PATH --model ID` prints one line per check and `ewp conformance: N passed, M skipped, K failed`; exit 0 when nothing failed. `omlx-conform replay --base-url URL [--uds PATH] --goldens FILE --masks FILE [--emit FILE]` prints `DIFF ...` lines and `replay: N exchanges, K with differences`; exit 0 without differences, 1 with.
- `tests/conformance/native_bin.py`: `native_binary(crate: str) -> Path` (cached; `cargo build --locked -p crate`; skip without cargo, fail on build error).
- `tests/conformance/tiny_model.py`: `MODEL_ID = "tiny-llama"`, `build_tiny_model(models_dir: Path, seed: int = 0) -> Path`. Greedy chat for `[{"role": "user", "content": "hello world"}]` has 6 prompt tokens.
- `tests/conformance/recorder.py`: `MASKS_FILE` (the committed `tests/conformance/goldens/http/masks.json`), the golden record shape `{"test", "seq", "request": {"method", "target", "headers", "body"}, "response": {"status", "headers", "body", "complete"}}`.

Chains: `live` (Tasks 1 to 6, one worktree, in order), `docs` (Tasks 7 and 8), `deps` (Task 9), and `exit` (Task 10, after all chains are merged). The chains touch disjoint files.

## Review Focus

The five failure modes most likely to bite a person running this integration, each pinned by a test in the task that owns the code:

1. **The engine protocol reachable from outside.** A client of the front door asking for `/_engine/v1/hello` must get 404 from the front door, and a server started without `--worker` must not serve EWP at all. Tests: `test_engine_paths_are_not_public` (Task 2), `test_the_public_app_has_no_engine_routes` (Task 1).
2. **EWP and the public API disagreeing about sampling.** A generation that leaves fields out must get the same defaults the public chat route applies, or text differs between hosts. Tests: `test_ewp_sampling_fills_what_the_generation_left_out` (Task 1), `test_ewp_text_equals_the_chat_stream_through_the_front_door` (Task 3).
3. **Orphaned workers.** Stopping a live server, and `kill -9` of the front door, must leave no worker process. Tests: `test_stop_leaves_no_process` (Task 2), `test_kill_9_of_the_front_door_ends_the_worker` (Task 5).
4. **A stale front door binary decides the result.** An `omlx-server` installed next to the interpreter by `make native` is preferred by `omlx serve` over the freshly built one; the helper must refuse to run in that case rather than test the wrong binary. Test: `test_an_installed_binary_that_differs_is_refused` (Task 2).
5. **A replay that cannot fail.** Masks that hide too much, or a replayer that compares nothing, would report zero differences for any answer; a changed answer recorded from the direct server must be reported through the front door as exactly one difference. Test: `test_a_changed_answer_is_reported` (Task 4).

---

## File Structure

| File | Responsibility | Task |
|---|---|---|
| `omlx/server.py` | `ewp_sampling` (the `resolve_sampling` of EWP, on `get_sampling_params`), `create_worker_app` (EWP beside the public app) | 1 |
| `omlx/cli.py` | `_bind_worker_socket` loads `omlx.server:create_worker_app` as a uvicorn factory | 1 |
| `tests/conformance/test_integration_worker_app.py` | the worker app routes, `ewp_sampling` values, the worker socket's app | 1 |
| `tests/conformance/live.py` | real `omlx serve` processes, direct and behind `omlx-server`, with the tiny model; readiness and teardown by pid | 2 |
| `tests/conformance/test_integration_live.py` | the helper's own behaviour: pids, 404 for `/_engine`, no leftover process, shadowing binary refused | 2 |
| `tests/conformance/test_integration_e7.py` | F1: EWP suite and EWP text on the live worker | 3 |
| `tests/conformance/test_integration_e2.py` | F2: live record and replay through the front door | 4 |
| `tests/conformance/probe_serve.py` | `omlx.cli` with a probe that timestamps `http.disconnect` | 5 |
| `tests/conformance/test_integration_e3.py` | F3: close-to-disconnect medians, `kill -9` shared fate | 5 |
| `tests/conformance/sdk/{package.json,package-lock.json,check.ts,.gitignore}` | the pinned official clients and the check they run | 6 |
| `tests/conformance/test_integration_sdk.py` | F5: the clients through the front door equal the direct server | 6 |
| `tests/conformance/test_integration_routes.py` | F4: every OpenAPI operation owned in `route_table.rs` | 7 |
| `docs/native/README.md`, `.gitignore`, `Makefile` | native README, golden-weight negation, `make conformance` | 8 |
| `native/Cargo.toml`, `native/crates/*/Cargo.toml` | dependency cleanup | 9 |

## Tasks

| # | Title | Chain | Purpose |
|---|---|---|---|
| 1 | EWP mounted in worker mode | live | `create_worker_app()` and `ewp_sampling()` in `omlx/server.py`; worker mode loads the worker app; unit tests |
| 2 | Live-process helper | live | `tests/conformance/live.py`: direct and front-door `omlx serve` with the tiny model, readiness by `/health`, teardown by pid; self-test |
| 3 | E7 on the real worker | live | `omlx-conform ewp` against the live worker socket; EWP text equals the chat stream through the front door |
| 4 | E2 on the real worker | live | record fixed public requests against the direct server, replay through the front door with `omlx-conform replay`; zero differences |
| 5 | E3 on the real worker | live | close-to-`http.disconnect` medians direct and through the front door within 10 ms over 50 runs; `kill -9` of the front door ends the worker within 2 s |
| 6 | Official clients through the front door | live | node `openai` and `@anthropic-ai/sdk` from a pinned lockfile; results equal the direct server's |
| 7 | Route-table coverage of the OpenAPI snapshot | docs | every operation of `openapi.json` has an owner in `route_table.rs` |
| 8 | Native README, golden-weight negation, `conformance` target | docs | `docs/native/README.md`, `.gitignore`, `Makefile` |
| 9 | Dependency cleanup | deps | remove unused dependencies and narrow feature sets in `native/**/Cargo.toml` |
| 10 | Exit check | exit | F1 to F5 on the merged branch |

### Task 1: EWP mounted in worker mode

**Model:** sonnet
**Chain:** live
**Depends on:** none

Scope item 1 (design R10): worker mode serves EWP v1 on the pyhost socket under `/_engine/v1`, and nothing else changes. The worker loads `omlx.server.create_worker_app` as a uvicorn factory instead of `omlx.server:app`. The worker app is a plain ASGI function, not a FastAPI app with a mount, because `omlx.server.app` has a lifespan (pool start, memory enforcer) that a Starlette `Mount` would not forward: lifespan and every path outside `/_engine` go straight to `app`; `/_engine` and `/_engine/...` go to a small FastAPI app (no docs, no OpenAPI) holding the EWP router. The EWP router is not added to `app`, so the OpenAPI snapshot, the route table test of track A and a server without `--worker` are untouched. `ewp_sampling` is the `resolve_sampling` callback the router takes: it completes the sampling of a generation through `get_sampling_params` exactly as the public chat route does (request value, then model settings, then global defaults), and passes `stop` and `seed` through when set.

The second front-door fix wave rewrites part of `serve_command` in `omlx/cli.py`; this task changes only one statement inside `_bind_worker_socket`, which that wave does not touch.

**Files:**
- Modify: `omlx/server.py` (insert after the function `get_sampling_params`, before `def _strip_synthetic_think_prefix`)
- Modify: `omlx/cli.py` (function `_bind_worker_socket`, one statement)
- Create: `tests/conformance/test_integration_worker_app.py`

**Interfaces:**
- Consumes: `omlx.worker.ewp_host.create_ewp_router(get_pool, keepalive_seconds=..., resolve_sampling=None) -> APIRouter`; `omlx.server.get_sampling_params(req_temperature, req_top_p, model_id=None, req_top_k=None, req_repetition_penalty=None, req_min_p=None, req_presence_penalty=None, req_frequency_penalty=None, req_max_tokens=None, ocr_defaults=None, req_xtc_probability=None, req_xtc_threshold=None) -> tuple` of `(temperature, top_p, top_k, repetition_penalty, min_p, presence_penalty, frequency_penalty, max_tokens, xtc_probability, xtc_threshold)`; `omlx.server._server_state.engine_pool`.
- Produces (used by Tasks 2 to 6 through a live worker):
  - `omlx.server.ewp_sampling(model_id: str, explicit: dict) -> dict` with the keys `temperature, top_p, top_k, repetition_penalty, min_p, presence_penalty, frequency_penalty, max_tokens, xtc_probability, xtc_threshold`, plus `stop` and `seed` when `explicit` has them.
  - `omlx.server.create_worker_app() -> ASGI callable`.
  - A live worker answers `GET /_engine/v1/hello` on its socket with its own pid.

- [ ] **Step 1: Write the failing tests**

Create `tests/conformance/test_integration_worker_app.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Worker mode serves EWP v1 under /_engine/v1 beside the public app."""

import os

import httpx
import mlx.core as mx
import pytest

from omlx import cli, server


@pytest.fixture
async def worker_client():
    transport = httpx.ASGITransport(app=server.create_worker_app())
    async with httpx.AsyncClient(transport=transport, base_url="http://w") as client:
        yield client


async def test_engine_paths_reach_the_ewp_router(worker_client):
    response = await worker_client.get("/_engine/v1/hello")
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


async def test_unknown_engine_paths_stay_in_the_engine_host(worker_client):
    for path in ("/_engine", "/_engine/v2/hello", "/_engine/v1/nope"):
        response = await worker_client.get(path)
        assert (response.status_code, response.json()) == (
            404,
            {"detail": "Not Found"},
        ), path


async def test_other_paths_reach_the_public_app(worker_client):
    response = await worker_client.get("/openapi.json")
    assert response.status_code == 200
    paths = response.json()["paths"]
    assert "/v1/chat/completions" in paths
    assert not [path for path in paths if path.startswith("/_engine")]


def test_the_public_app_has_no_engine_routes():
    paths = [getattr(route, "path", "") for route in server.app.routes]
    assert not [path for path in paths if path.startswith("/_engine")]


def test_ewp_sampling_fills_what_the_generation_left_out():
    assert server.ewp_sampling("tiny-llama", {}) == {
        "temperature": 1.0,
        "top_p": 0.95,
        "top_k": 0,
        "repetition_penalty": 1.0,
        "min_p": 0.0,
        "presence_penalty": 0.0,
        "frequency_penalty": 0.0,
        "max_tokens": 32768,
        "xtc_probability": 0.0,
        "xtc_threshold": 0.1,
    }


def test_ewp_sampling_keeps_what_the_generation_set():
    explicit = {
        "max_tokens": 16,
        "temperature": 0.0,
        "top_p": 0.5,
        "top_k": 7,
        "min_p": 0.1,
        "repetition_penalty": 1.2,
        "presence_penalty": 0.3,
        "frequency_penalty": 0.4,
        "stop": ["."],
        "seed": 11,
    }
    assert server.ewp_sampling("tiny-llama", explicit) == {
        **explicit,
        "xtc_probability": 0.0,
        "xtc_threshold": 0.1,
    }


def test_worker_socket_serves_the_worker_app(tmp_path):
    config, sockets = cli._bind_worker_socket(
        str(tmp_path / "pyhost.sock"), log_level="warning"
    )
    try:
        assert (config.app, config.factory) == ("omlx.server:create_worker_app", True)
    finally:
        for sock in sockets:
            sock.close()
```

The two `ewp_sampling` values are the defaults of `SamplingDefaults` and of `get_sampling_params` for a model without settings (`_server_state.settings_manager` is `None` in a fresh test process): temperature 1.0, top_p 0.95, top_k 0, repetition_penalty 1.0, max_tokens 32768, and 0.0, 0.0, 0.0, 0.0, 0.1 for min_p, presence, frequency, xtc_probability, xtc_threshold.

- [ ] **Step 2: Run them to verify they fail**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_worker_app.py 2>&1 | grep -E "passed|failed"`
Expected: `3 failed, 1 passed, 1 warning, 3 errors` (the three tests on the `worker_client` fixture error because `create_worker_app` does not exist, the two `ewp_sampling` tests fail on the missing function, the socket test sees `('omlx.server:app', False)`; `test_the_public_app_has_no_engine_routes` passes already and must keep passing).

- [ ] **Step 3: Add `ewp_sampling` and `create_worker_app` to `omlx/server.py`**

Insert this block directly after the `return (...)` that ends `get_sampling_params` (the tuple ending in `xtc_threshold,` and `)`), so that two blank lines separate it from `def get_sampling_params`'s body above and from `def _strip_synthetic_think_prefix` below. `FastAPI` is already imported at the top of `omlx/server.py`; the EWP import stays inside the function so that importing `omlx.server` does not import the EWP host.

```python
_SAMPLING_KEYS = (
    "temperature",
    "top_p",
    "top_k",
    "repetition_penalty",
    "min_p",
    "presence_penalty",
    "frequency_penalty",
    "max_tokens",
    "xtc_probability",
    "xtc_threshold",
)


def ewp_sampling(model_id: str, explicit: dict) -> dict:
    """Complete the sampling of an EWP generation the way the public routes do.

    ``explicit`` holds the sampling fields the generation set. The values the
    request left out come from the model and global settings through
    ``get_sampling_params``; ``stop`` and ``seed`` pass through when set.
    """
    values = get_sampling_params(
        explicit.get("temperature"),
        explicit.get("top_p"),
        model_id,
        req_top_k=explicit.get("top_k"),
        req_repetition_penalty=explicit.get("repetition_penalty"),
        req_min_p=explicit.get("min_p"),
        req_presence_penalty=explicit.get("presence_penalty"),
        req_frequency_penalty=explicit.get("frequency_penalty"),
        req_max_tokens=explicit.get("max_tokens"),
    )
    kwargs = dict(zip(_SAMPLING_KEYS, values, strict=True))
    for key in ("stop", "seed"):
        if key in explicit:
            kwargs[key] = explicit[key]
    return kwargs


def create_worker_app():
    """Return the ASGI app a worker serves on its Unix socket.

    Paths under ``/_engine`` go to the EWP v1 router; every other request and
    the lifespan go to ``app``. The front door answers 404 for ``/_engine`` to
    its clients, so only processes that can open the socket reach the router.
    """
    from .worker.ewp_host import create_ewp_router

    engine_host = FastAPI(openapi_url=None, docs_url=None, redoc_url=None)
    engine_host.include_router(
        create_ewp_router(
            lambda: _server_state.engine_pool, resolve_sampling=ewp_sampling
        )
    )

    async def worker_app(scope, receive, send):
        path = scope.get("path", "")
        if path == "/_engine" or path.startswith("/_engine/"):
            await engine_host(scope, receive, send)
        else:
            await app(scope, receive, send)

    return worker_app
```

- [ ] **Step 4: Serve the worker app on the worker socket**

In `omlx/cli.py`, function `_bind_worker_socket`, replace the statement

```python
    config = WorkerConfig("omlx.server:app", uds=uds, **options)
```

with

```python
    config = WorkerConfig(
        "omlx.server:create_worker_app", factory=True, uds=uds, **options
    )
```

`WorkerConfig.load` (track A) still wraps the loaded app in `PeerScopeMiddleware`, outermost.

- [ ] **Step 5: Run the tests to verify they pass**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_worker_app.py tests/test_worker_mode.py tests/test_ewp_host.py 2>&1 | grep -E "passed|failed"`
Expected: `52 passed, 1 warning` (7 new, the rest from the two existing files, which must keep passing; if the second fix wave added tests to `tests/test_worker_mode.py` the count is higher, with no `failed`).

Run: `ruff check tests/conformance/test_integration_worker_app.py && ruff format --check tests/conformance/test_integration_worker_app.py`
Expected: `All checks passed!` and `1 file already formatted`.

- [ ] **Step 6: Commit**

```bash
git add omlx/server.py omlx/cli.py tests/conformance/test_integration_worker_app.py
git commit -m "feat: serve EWP v1 on the worker socket"
```

End the message with your session's attribution trailer lines.

### Task 2: Live-process helper

**Model:** opus
**Chain:** live
**Depends on:** 1

Scope item 2. The gates of Tasks 3 to 6 need a real `omlx serve` with the tiny model, once directly and once behind a real `omlx-server`. This task writes the helper and pins its behaviour. Each server gets its own base directory (holding `settings.json` with `server.front_door` and an API key, and `serve.log`) under a temporary directory in `/tmp` (Unix socket paths must stay under 104 bytes, so not pytest's `tmp_path`), an ephemeral port, and `HF_HUB_OFFLINE=1`. Both read the tiny model from one shared `models` folder built by `build_tiny_model`. Readiness is polled on `/health` (a 0.1 s `process.wait` between polls doubles as the check that the child is still alive; a child that exits fails the test with its log). In front-door mode `omlx serve` execs `omlx-server` in the same process, so the `Popen` pid is the front door; the worker pid comes from EWP `hello` on `<base>/run/pyhost-<port>.sock` (Task 1). `stop()` sends SIGTERM to the front door (which forwards it), and then waits, with `pidfd_open` and `poll` rather than sleeps, until every child the front door had (worker and, after the second fix wave, the reaper) has ended. `omlx serve` looks for `omlx-server` next to `sys.executable` before `PATH`, so a `make native` install there would silently replace the freshly built binary: the helper refuses to start in that case.

**Files:**
- Create: `tests/conformance/live.py`
- Create: `tests/conformance/test_integration_live.py`

**Interfaces:**
- Consumes: `tests.conformance.native_bin.native_binary(crate: str) -> Path`; `tests.conformance.tiny_model.MODEL_ID`, `build_tiny_model(models_dir: Path, seed: int = 0) -> Path`; Task 1's `GET /_engine/v1/hello` on the worker socket.
- Produces (used by Tasks 3 to 6), all in `tests.conformance.live`:
  - `API_KEY: str` (`"sk-omlx-live-0123456789"`), `MODEL_ID` (re-exported), `REPO_ROOT: Path`
  - `free_port() -> int`, `shadowing_binary(built: Path, interpreter: Path) -> Path | None`, `wait_gone(pid: int, seconds: float) -> bool`, `child_pids(pid: int) -> set[int]`, `parent_pid(pid: int) -> int`
  - `class LiveServer` with `process: subprocess.Popen`, `base: Path`, `port: int`, `front_door: bool`, `log: Path`, `worker_pid: int` (set by `wait_ready`), properties `pid`, `base_url` (`http://127.0.0.1:<port>`), `worker_socket`, methods `client(**httpx_options) -> httpx.Client` (sends `authorization: Bearer API_KEY`), `engine_client() -> httpx.Client` (worker socket), `wait_ready() -> None`, `stop() -> int` (the `Popen` return code; `-15` after SIGTERM)
  - `start_server(directory: Path, models: Path, *, front_door: Path | None = None, module: str = "omlx.cli", module_args: Sequence[str] = ()) -> LiveServer` (base directory `directory/"direct"` or `directory/"front-door"`; runs `python -m <module> <module_args...> serve --base-path B --port P --model-dir M`)
  - `live_pair(directory: Path, front_door: Path, *, module: str = "omlx.cli", module_args: Sequence[str] = ()) -> ContextManager[tuple[LiveServer, LiveServer]]` (builds the model into `directory/"models"`, yields `(direct, door)` once both are ready, stops both on exit)

- [ ] **Step 1: Write the failing test**

Create `tests/conformance/test_integration_live.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The live-process helper: a real omlx serve, direct and behind the front door."""

import signal
import tempfile
from pathlib import Path

import pytest

from tests.conformance.live import (
    MODEL_ID,
    child_pids,
    live_pair,
    parent_pid,
    shadowing_binary,
    start_server,
    wait_gone,
)
from tests.conformance.native_bin import native_binary
from tests.conformance.tiny_model import build_tiny_model


@pytest.fixture(scope="module")
def servers():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(Path(directory), front_door) as pair,
    ):
        yield pair


def test_health_reports_the_process_the_client_reached(servers):
    direct, door = servers
    with direct.client() as client:
        assert client.get("/health").json()["pid"] == direct.pid
    with door.client() as client:
        assert client.get("/health").json()["pid"] == door.pid
    assert door.worker_pid != door.pid
    assert parent_pid(door.worker_pid) == door.pid


def test_both_serve_only_the_tiny_model(servers):
    for server in servers:
        with server.client() as client:
            response = client.get("/v1/models")
        assert response.status_code == 200
        assert [model["id"] for model in response.json()["data"]] == [MODEL_ID]


def test_engine_paths_are_not_public(servers):
    direct, door = servers
    for server in servers:
        with server.client() as client:
            assert client.get("/_engine/v1/hello").status_code == 404
    assert not direct.worker_socket.exists()
    with door.engine_client() as engine:
        hello = engine.get("/_engine/v1/hello")
    assert hello.status_code == 200
    assert (hello.json()["ewp"], hello.json()["pid"]) == (1, door.worker_pid)


def test_stop_leaves_no_process():
    front_door = native_binary("omlx-server")
    with tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory:
        models = Path(directory) / "models"
        build_tiny_model(models)
        server = start_server(Path(directory), models, front_door=front_door)
        try:
            server.wait_ready()
            children = child_pids(server.pid)
        finally:
            status = server.stop()
        assert server.worker_pid in children
        assert status == -signal.SIGTERM
        assert [pid for pid in {server.pid, *children} if not wait_gone(pid, 0)] == []


def test_an_installed_binary_that_differs_is_refused(tmp_path):
    built = tmp_path / "target" / "omlx-server"
    built.parent.mkdir()
    built.write_text("built")
    interpreter = tmp_path / "bin" / "python"
    interpreter.parent.mkdir()
    assert shadowing_binary(built, interpreter) is None
    (interpreter.parent / "omlx-server").symlink_to(built)
    assert shadowing_binary(built, interpreter) is None
    (interpreter.parent / "omlx-server").unlink()
    (interpreter.parent / "omlx-server").write_text("stale")
    assert shadowing_binary(built, interpreter) == interpreter.parent / "omlx-server"
```

- [ ] **Step 2: Run it to verify it fails**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_live.py 2>&1 | grep -E "ModuleNotFoundError|error in"`
Expected: `E   ModuleNotFoundError: No module named 'tests.conformance.live'` and `1 error in ...`.

- [ ] **Step 3: Write the helper**

Create `tests/conformance/live.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Real ``omlx serve`` processes with the tiny model, for the integration gates.

A live server runs in its own temporary base directory on an ephemeral port,
directly or behind the native front door (``server.front_door = "native"``),
and is torn down by pid. Readiness is polled on ``/health``.
"""

import contextlib
import json
import os
import select
import signal
import socket
import subprocess
import sys
import time
from collections.abc import Iterator, Sequence
from dataclasses import dataclass, field
from pathlib import Path

import httpx
import pytest

from tests.conformance.tiny_model import MODEL_ID, build_tiny_model

REPO_ROOT = Path(__file__).resolve().parents[2]
API_KEY = "sk-omlx-live-0123456789"
READY_SECONDS = 180.0
STOP_SECONDS = 60.0


def free_port() -> int:
    """Return a TCP port on 127.0.0.1 that nothing listens on right now."""
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def shadowing_binary(built: Path, interpreter: Path) -> Path | None:
    """The ``omlx-server`` next to ``interpreter`` when it is not ``built``.

    ``omlx serve`` prefers that file to the one on ``PATH``, so a stale
    ``make native`` install would otherwise be tested instead of ``built``.
    """
    installed = interpreter.with_name("omlx-server")
    if installed.exists() and not installed.samefile(built):
        return installed
    return None


def wait_gone(pid: int, seconds: float) -> bool:
    """Wait until process ``pid`` has ended; False when it outlives ``seconds``."""
    try:
        descriptor = os.pidfd_open(pid)
    except ProcessLookupError:
        return True
    try:
        poller = select.poll()
        poller.register(descriptor, select.POLLIN)
        return bool(poller.poll(seconds * 1000))
    finally:
        os.close(descriptor)


def child_pids(pid: int) -> set[int]:
    """The children of process ``pid``, from ``/proc``; empty once it has ended."""
    children = set()
    for task in Path(f"/proc/{pid}/task").glob("*"):
        with contextlib.suppress(OSError):
            children.update(int(c) for c in (task / "children").read_text().split())
    return children


def parent_pid(pid: int) -> int:
    """The parent of process ``pid``, from ``/proc``."""
    stat = Path(f"/proc/{pid}/stat").read_text()
    return int(stat.rsplit(")", 1)[1].split()[1])


@dataclass
class LiveServer:
    """One running ``omlx serve`` and what the tests need to reach it."""

    process: subprocess.Popen
    base: Path
    port: int
    front_door: bool
    log: Path
    worker_pid: int = field(init=False, default=0)

    @property
    def pid(self) -> int:
        return self.process.pid

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def worker_socket(self) -> Path:
        return self.base / "run" / f"pyhost-{self.port}.sock"

    def client(self, **options) -> httpx.Client:
        """An HTTP client for the public port that sends the API key."""
        return httpx.Client(
            base_url=self.base_url,
            headers={"authorization": f"Bearer {API_KEY}"},
            timeout=options.pop("timeout", 60),
            **options,
        )

    def engine_client(self) -> httpx.Client:
        """An HTTP client for the worker socket (front door mode only)."""
        return httpx.Client(
            transport=httpx.HTTPTransport(uds=str(self.worker_socket)),
            base_url="http://pyhost",
            timeout=60,
        )

    def wait_ready(self) -> None:
        deadline = time.monotonic() + READY_SECONDS
        with httpx.Client(base_url=self.base_url, timeout=5) as client:
            while time.monotonic() < deadline:
                with contextlib.suppress(httpx.TransportError):
                    if client.get("/health").status_code == 200:
                        break
                try:
                    self.process.wait(timeout=0.1)
                except subprocess.TimeoutExpired:
                    continue
                pytest.fail(
                    f"omlx serve exited with {self.process.returncode}:\n"
                    + self.log.read_text(errors="replace"),
                    pytrace=False,
                )
            else:
                self.stop()
                pytest.fail(f"omlx serve was not ready in {READY_SECONDS} s")
        if self.front_door:
            with self.engine_client() as engine:
                self.worker_pid = engine.get("/_engine/v1/hello").json()["pid"]
        else:
            self.worker_pid = self.pid

    def stop(self) -> int:
        """SIGTERM the server, wait for it and its children; return the exit status."""
        workers = child_pids(self.pid) | ({self.worker_pid} - {0, self.pid})
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(timeout=STOP_SECONDS)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        for pid in workers:
            if not wait_gone(pid, STOP_SECONDS):
                with contextlib.suppress(ProcessLookupError):
                    os.kill(pid, signal.SIGKILL)
        return self.process.returncode


def write_settings(base: Path, front_door: bool) -> None:
    base.mkdir(parents=True, exist_ok=True)
    settings = {
        "server": {"front_door": "native" if front_door else "python"},
        "auth": {"api_key": API_KEY},
    }
    (base / "settings.json").write_text(json.dumps(settings), encoding="utf-8")


def start_server(
    directory: Path,
    models: Path,
    *,
    front_door: Path | None = None,
    module: str = "omlx.cli",
    module_args: Sequence[str] = (),
) -> LiveServer:
    """Start ``python -m <module> <module_args> serve`` for the models in ``models``.

    With ``front_door`` (the ``omlx-server`` binary) the server runs behind the
    native front door. The caller waits with ``wait_ready`` and ends it with
    ``stop``.
    """
    if front_door is not None:
        shadow = shadowing_binary(front_door, Path(sys.executable))
        if shadow is not None:
            pytest.fail(
                f"{shadow} would be used instead of {front_door}; "
                "remove it or run `make native` again",
                pytrace=False,
            )
    port = free_port()
    base = directory / ("front-door" if front_door else "direct")
    write_settings(base, front_door is not None)
    log = base / "serve.log"
    env = {**os.environ, "HF_HUB_OFFLINE": "1"}
    if front_door is not None:
        env["PATH"] = os.pathsep.join([str(front_door.parent), env.get("PATH", "")])
    with log.open("wb") as output:
        process = subprocess.Popen(
            [
                sys.executable,
                "-m",
                module,
                *module_args,
                "serve",
                "--base-path",
                str(base),
                "--port",
                str(port),
                "--model-dir",
                str(models),
            ],
            cwd=REPO_ROOT,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=output,
            stderr=subprocess.STDOUT,
        )
    return LiveServer(process, base, port, front_door is not None, log)


@contextlib.contextmanager
def live_pair(
    directory: Path,
    front_door: Path,
    *,
    module: str = "omlx.cli",
    module_args: Sequence[str] = (),
) -> Iterator[tuple[LiveServer, LiveServer]]:
    """A direct server and one behind the front door, both with the tiny model."""
    models = directory / "models"
    build_tiny_model(models)
    servers = [
        start_server(directory, models, module=module, module_args=module_args),
        start_server(
            directory,
            models,
            front_door=front_door,
            module=module,
            module_args=module_args,
        ),
    ]
    try:
        for server in servers:
            server.wait_ready()
        yield servers[0], servers[1]
    finally:
        for server in servers:
            server.stop()


__all__ = [
    "API_KEY",
    "MODEL_ID",
    "LiveServer",
    "child_pids",
    "free_port",
    "live_pair",
    "parent_pid",
    "shadowing_binary",
    "start_server",
    "wait_gone",
]
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_live.py 2>&1 | grep -E "passed|failed"`
Expected: `5 passed` (about 20 to 30 s; the first run also builds `omlx-server` with cargo).

Run: `ps -eo stat=,args= | grep -E "omlx-server|omlx.cli serve|probe_serve" | grep -v -E "^Z|grep"; ls /tmp | grep -c "^live"`
Expected: no process line, and `0`. (A worker orphaned by a test that kills its front door is reparented to PID 1 and may show for a moment as a zombie `[omlx-server] <defunct>`, the worker's process title; zombies are excluded because they no longer run.)

Run: `ruff check tests/conformance/live.py tests/conformance/test_integration_live.py && ruff format --check tests/conformance/live.py tests/conformance/test_integration_live.py`
Expected: `All checks passed!` and `2 files already formatted`.

- [ ] **Step 5: Commit**

```bash
git add tests/conformance/live.py tests/conformance/test_integration_live.py
git commit -m "test: start live omlx serve processes behind the front door"
```

End the message with your session's attribution trailer lines.

### Task 3: E7 on the real worker

**Model:** sonnet
**Chain:** live
**Depends on:** 1, 2

Scope item 3 and exit criterion F1 (with Task 1). Track B proved E7 on a test host that mounts the router by hand (`tests/conformance/tiny_host.py`); here the same two checks run against the worker that `omlx serve` starts behind `omlx-server`: the conformance suite of `omlx-conform ewp` on the worker socket (embeddings and rerank are skipped because the tiny model is a plain decoder), and the text reassembled from the EWP `out` events of a greedy generation equals the text of the `/v1/chat/completions` stream for the same request sent through the front door, with the same finish reason and token counts. Only the front-door server is needed, so the module starts one server, not a pair. The generated words are not pinned: they are CPU numerics (in planning the 16 words were `mike this mike mike mike charlie mike charlie mike mike mike over three charlie charlie helpful`), and the gate is equality between the two paths.

**Files:**
- Create: `tests/conformance/test_integration_e7.py`

**Interfaces:**
- Consumes: from Task 2, `tests.conformance.live.MODEL_ID`, `start_server(directory, models, *, front_door=None, module="omlx.cli", module_args=()) -> LiveServer`, `LiveServer.wait_ready()`, `.stop()`, `.client()`, `.engine_client()`, `.worker_socket`; `tests.conformance.native_bin.native_binary(crate) -> Path`; `tests.conformance.tiny_model.build_tiny_model(models_dir) -> Path`; the `omlx-conform ewp` output lines (track B).
- Produces: the F1 gate, `tests/conformance/test_integration_e7.py` (2 tests).

- [ ] **Step 1: Write the test**

Create `tests/conformance/test_integration_e7.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""E7 on a real worker: the EWP suite and EWP text against the public chat stream."""

import json
import subprocess
import tempfile
from pathlib import Path

import pytest

from tests.conformance.live import MODEL_ID, start_server
from tests.conformance.native_bin import native_binary
from tests.conformance.tiny_model import build_tiny_model

MESSAGES = [{"role": "user", "content": "hello world"}]


@pytest.fixture(scope="module")
def door():
    front_door = native_binary("omlx-server")
    with tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory:
        models = Path(directory) / "models"
        build_tiny_model(models)
        server = start_server(Path(directory), models, front_door=front_door)
        try:
            server.wait_ready()
            yield server
        finally:
            server.stop()


def events(text: str) -> list[tuple[str, dict]]:
    found = []
    for frame in text.split("\n\n"):
        if frame.startswith("event: "):
            name, data = frame.split("\n", 1)
            found.append((name[len("event: ") :], json.loads(data[len("data: ") :])))
    return found


def test_ewp_text_equals_the_chat_stream_through_the_front_door(door):
    with door.engine_client() as engine:
        response = engine.post(
            "/_engine/v1/generations",
            json={
                "id": "e7-live",
                "model": MODEL_ID,
                "input": {"type": "chat", "messages": MESSAGES},
                "sampling": {"max_tokens": 16, "temperature": 0},
            },
        )
    assert response.status_code == 200
    outs = [data for name, data in events(response.text) if name == "out"]
    assert [name for name, _ in events(response.text)][0] == "queued"
    assert outs[-1]["finished"] is True
    assert (outs[-1]["prompt_tokens"], outs[-1]["completion_tokens"]) == (6, 16)
    ewp_text = "".join(data["new_text"] for data in outs)

    with door.client() as client:
        chat = client.post(
            "/v1/chat/completions",
            json={
                "model": MODEL_ID,
                "messages": MESSAGES,
                "max_tokens": 16,
                "temperature": 0,
                "stream": True,
                "stream_options": {"include_usage": True},
            },
        )
    assert chat.status_code == 200
    chunks = [
        json.loads(line[len("data: ") :])
        for line in chat.text.splitlines()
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
    assert len(chat_text.split()) == 16
    assert finish == [outs[-1]["finish_reason"]] == ["length"]
    assert (usage["prompt_tokens"], usage["completion_tokens"]) == (6, 16)


def test_ewp_suite_passes_on_the_live_worker(door):
    conform = native_binary("omlx-conform")
    result = subprocess.run(
        [str(conform), "ewp", "--uds", str(door.worker_socket), "--model", MODEL_ID],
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

- [ ] **Step 2: Run it**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e7.py 2>&1 | grep -E "passed|failed"`
Expected: `2 passed` (about 15 s). This is a gate over code that Tasks 1 and 2 already wrote, so it passes at once. To see that it can fail, temporarily change `"temperature": 0` in the EWP request to `"temperature": 1.5` and run again: `test_ewp_text_equals_the_chat_stream_through_the_front_door` fails (in planning on the token count, `assert (6, 13) == (6, 16)`: the sampled generation is no longer the greedy one). Undo the change.

Run: `ruff check tests/conformance/test_integration_e7.py && ruff format --check tests/conformance/test_integration_e7.py`
Expected: `All checks passed!` and `1 file already formatted`.

- [ ] **Step 3: Commit**

```bash
git add tests/conformance/test_integration_e7.py
git commit -m "test: run E7 against a live worker behind the front door"
```

End the message with your session's attribution trailer lines.

### Task 4: E2 on the real worker

**Model:** sonnet
**Chain:** live
**Depends on:** 2

Scope item 4 and exit criterion F2. A fixed list of ten public requests (models list, health, chat completions unary and streamed, completions unary and streamed, Anthropic messages unary and streamed, an unknown model, a wrong API key) is sent to the direct server and recorded in the golden record shape of `tests/conformance/recorder.py`; `omlx-conform replay` then sends the same requests through the front door and compares the answers with its semantic stream comparator. All generation is greedy (`temperature: 0`), so the text is equal. The committed masks (`tests/conformance/goldens/http/masks.json`, track B) are extended at run time by `LIVE_MASKS`, the fields that differ between two runs of one server: wall-clock durations in `usage`, and the pool's memory state in `/health` (whether the model is loaded yet depends on the order in which this module's tests ran; the ceiling follows free memory). Every other field, status line and header is compared. The records are not committed: generated text differs between CPU and Metal. A third test seeds a change into one recorded answer and checks that the replay reports exactly that difference, so the gate is shown to be able to fail.

In planning, without `/usage/time_to_first_visible_token` in `TIMING` the stream exchange differed in two of three runs (`golden 0.02 != actual 0.01`); with the list below, five consecutive runs had zero differences.

**Files:**
- Create: `tests/conformance/test_integration_e2.py`

**Interfaces:**
- Consumes: from Task 2, `tests.conformance.live.API_KEY`, `MODEL_ID`, `live_pair(directory, front_door) -> ContextManager[tuple[LiveServer, LiveServer]]`, `LiveServer.base_url`; `tests.conformance.recorder.MASKS_FILE: Path`; `tests.conformance.native_bin.native_binary(crate) -> Path`; the `omlx-conform replay` CLI and its output (`DIFF <test> #<seq> <METHOD> <target>: <difference>` lines, then `replay: N exchanges, K with differences`; exit 0 or 1).
- Produces: the F2 gate, `tests/conformance/test_integration_e2.py` (3 tests).

- [ ] **Step 1: Write the test**

Create `tests/conformance/test_integration_e2.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""E2 on a real worker: public exchanges recorded directly replay through the front door.

The exchanges are recorded at run time and never committed: generated text
depends on the MLX device (CPU here, Metal on a Mac).
"""

import copy
import json
import subprocess
import tempfile
from pathlib import Path

import httpx
import pytest

from tests.conformance.live import API_KEY, MODEL_ID, live_pair
from tests.conformance.native_bin import native_binary
from tests.conformance.recorder import MASKS_FILE

# Fields that differ between two runs of one server: wall-clock durations and
# the memory state of the pool. Everything else is compared.
TIMING = [
    "/usage/time_to_first_token",
    "/usage/total_time",
    "/usage/prompt_eval_duration",
    "/usage/generation_duration",
    "/usage/time_to_first_visible_token",
]
LIVE_MASKS = {
    "/health": [
        "/engine_pool/loaded_count",
        "/engine_pool/final_ceiling",
        "/engine_pool/current_model_memory",
    ],
    "/v1/chat/completions": TIMING,
    "/v1/completions": TIMING,
}

JSON = {"content-type": "application/json"}
BEARER = {"authorization": f"Bearer {API_KEY}"}
ANTHROPIC = {"x-api-key": API_KEY, "anthropic-version": "2023-06-01"}
MESSAGES = [{"role": "user", "content": "hello world"}]
CHAT = {"model": MODEL_ID, "messages": MESSAGES, "max_tokens": 8, "temperature": 0}
COMPLETION = {
    "model": MODEL_ID,
    "prompt": "hello world",
    "max_tokens": 8,
    "temperature": 0,
}
REQUESTS = [
    ("models", "GET", "/v1/models", BEARER, None),
    ("health", "GET", "/health", {}, None),
    ("chat", "POST", "/v1/chat/completions", BEARER | JSON, CHAT),
    (
        "chat_stream",
        "POST",
        "/v1/chat/completions",
        BEARER | JSON,
        CHAT | {"stream": True, "stream_options": {"include_usage": True}},
    ),
    ("completion", "POST", "/v1/completions", BEARER | JSON, COMPLETION),
    (
        "completion_stream",
        "POST",
        "/v1/completions",
        BEARER | JSON,
        COMPLETION | {"stream": True},
    ),
    ("messages", "POST", "/v1/messages", ANTHROPIC | JSON, CHAT),
    (
        "messages_stream",
        "POST",
        "/v1/messages",
        ANTHROPIC | JSON,
        CHAT | {"stream": True},
    ),
    (
        "unknown_model",
        "POST",
        "/v1/chat/completions",
        BEARER | JSON,
        CHAT | {"model": "no-such-model"},
    ),
    ("wrong_key", "GET", "/v1/models", {"authorization": "Bearer sk-wrong"}, None),
]


@pytest.fixture(scope="module")
def servers():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(Path(directory), front_door) as pair,
    ):
        yield pair


def record(base_url: str) -> list[dict]:
    """Send REQUESTS to ``base_url`` and return them as golden records."""
    records = []
    with httpx.Client(base_url=base_url, timeout=60) as client:
        for name, method, target, headers, body in REQUESTS:
            content = b"" if body is None else json.dumps(body).encode()
            request = client.build_request(
                method, target, headers=headers, content=content
            )
            response = client.send(request)
            records.append(
                {
                    "test": f"live::{name}",
                    "seq": 0,
                    "request": {
                        "method": method,
                        "target": target,
                        "headers": [
                            [k.lower(), v] for k, v in request.headers.multi_items()
                        ],
                        "body": content.decode(),
                    },
                    "response": {
                        "status": response.status_code,
                        "headers": [
                            [k.lower(), v] for k, v in response.headers.multi_items()
                        ],
                        "body": response.text,
                        "complete": True,
                    },
                }
            )
    return records


def live_masks() -> dict:
    """The committed masks plus LIVE_MASKS."""
    masks = json.loads(MASKS_FILE.read_text(encoding="utf-8"))
    rules = {rule["path"]: rule for rule in masks["rules"]}
    for path, pointers in LIVE_MASKS.items():
        rules[path]["json"] = rules[path]["json"] + pointers
    return masks


def replay(
    base_url: str, records: list[dict], directory: Path
) -> subprocess.CompletedProcess:
    goldens = directory / "live.jsonl"
    goldens.write_text("".join(json.dumps(r) + "\n" for r in records), encoding="utf-8")
    masks = directory / "masks.json"
    masks.write_text(json.dumps(live_masks()), encoding="utf-8")
    return subprocess.run(
        [
            str(native_binary("omlx-conform")),
            "replay",
            "--base-url",
            base_url,
            "--goldens",
            str(goldens),
            "--masks",
            str(masks),
        ],
        capture_output=True,
        text=True,
        timeout=300,
    )


def test_recorded_requests_cover_the_public_dialects(servers):
    direct, _ = servers
    records = record(direct.base_url)
    statuses = {r["test"]: r["response"]["status"] for r in records}
    assert statuses == {
        "live::models": 200,
        "live::health": 200,
        "live::chat": 200,
        "live::chat_stream": 200,
        "live::completion": 200,
        "live::completion_stream": 200,
        "live::messages": 200,
        "live::messages_stream": 200,
        "live::unknown_model": 404,
        "live::wrong_key": 401,
    }


def test_direct_exchanges_replay_through_the_front_door(servers, tmp_path):
    direct, door = servers
    result = replay(door.base_url, record(direct.base_url), tmp_path)
    assert result.stdout.splitlines() == ["replay: 10 exchanges, 0 with differences"]
    assert result.returncode == 0


def test_a_changed_answer_is_reported(servers, tmp_path):
    direct, door = servers
    records = record(direct.base_url)
    changed = copy.deepcopy(records)
    chat = next(r for r in changed if r["test"] == "live::chat")
    body = json.loads(chat["response"]["body"])
    body["choices"][0]["message"]["content"] = "changed"
    chat["response"]["body"] = json.dumps(body)
    result = replay(door.base_url, changed, tmp_path)
    lines = result.stdout.splitlines()
    assert lines[-1] == "replay: 10 exchanges, 1 with differences"
    assert lines[0].startswith(
        "DIFF live::chat #0 POST /v1/chat/completions: "
        'body /choices/0/message/content: golden "changed" != actual '
    )
    assert result.returncode == 1
```

- [ ] **Step 2: Run it**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e2.py 2>&1 | grep -E "passed|failed"`
Expected: `3 passed` (about 15 s). Run it two more times; each run must print `3 passed` (a timing field missing from `LIVE_MASKS` shows up as an intermittent `DIFF ... /usage/<field>` line; add only a wall-clock duration field to `TIMING`, never a field that carries content or token counts).

Run: `ruff check tests/conformance/test_integration_e2.py && ruff format --check tests/conformance/test_integration_e2.py`
Expected: `All checks passed!` and `1 file already formatted`.

- [ ] **Step 3: Commit**

```bash
git add tests/conformance/test_integration_e2.py
git commit -m "test: replay live public exchanges through the front door"
```

End the message with your session's attribution trailer lines.

### Task 5: E3 on the real worker

**Model:** opus
**Chain:** live
**Depends on:** 2

Scope item 5 and exit criterion F3. Design 7: a client that closes a stream must reach the engine as `http.disconnect` about as fast through the front door as directly. The delay is measured from the moment the client closes its socket (in the test process) to the moment the app's `receive` returns `http.disconnect` (in the server process); both read `CLOCK_MONOTONIC` (`time.monotonic_ns`), which is one clock for all processes on Linux. To timestamp inside a real `omlx serve` without changing product code, both servers run under a probe launcher, `python -m tests.conformance.probe_serve serve ...`, which patches `uvicorn.Config.load` in that child process only, so every app uvicorn loads is wrapped in `DisconnectProbe`. In front-door mode `omlx serve` execs `omlx-server` with `sys.orig_argv`, so the worker runs under the probe too; `WorkerConfig.load` calls the patched `uvicorn.Config.load` and then adds `PeerScopeMiddleware` outside the probe. The probe answers `GET /_probe/disconnects?after=N` itself (no API key, path unknown to the route table, so the front door forwards it), waiting on a condition until more than `N` disconnects were seen: no sleeps. Each run opens a raw socket, sends a streamed greedy chat request with `max_tokens` 4096, reads until the first generated token arrives (the first chunk only carries the role), closes, and asks the probe for the new timestamp. Fifty runs each, medians compared, limit 10 ms.

The second check of E3: `kill -9` of the front door ends the worker within 2 s (lifeline EOF; after the second fix wave also the reaper), measured with `pidfd_open` and `poll`, not sleeps. It records every child of the front door before the kill (worker, and the reaper once the fix wave is merged) and requires all of them to end.

The numbers are reported as junit properties (`record_property`), not printed. In planning: medians direct 0.292 to 0.703 ms, front door 0.891 to 1.117 ms over three runs; worker gone 51 to 64 ms after `kill -9`.

**Files:**
- Create: `tests/conformance/probe_serve.py`
- Create: `tests/conformance/test_integration_e3.py`

**Interfaces:**
- Consumes: from Task 2, `tests.conformance.live.API_KEY`, `MODEL_ID`, `LiveServer` (`.port`, `.pid`, `.worker_pid`, `.base_url`, `.process`, `.wait_ready()`, `.stop()`), `child_pids(pid) -> set[int]`, `live_pair(directory, front_door, *, module=..., module_args=()) -> ContextManager[tuple[LiveServer, LiveServer]]`, `start_server(directory, models, *, front_door=None, ...) -> LiveServer`, `wait_gone(pid, seconds) -> bool`; `tests.conformance.native_bin.native_binary(crate) -> Path`; `tests.conformance.tiny_model.build_tiny_model(models_dir) -> Path`; `omlx.cli.main() -> None` (reads `sys.argv[1:]`).
- Produces: the F3 gate, `tests/conformance/test_integration_e3.py` (2 tests), with junit properties `median_direct_ms`, `median_front_door_ms`, `worker_gone_ms`; `tests.conformance.probe_serve.DisconnectProbe`, `PROBE_PATH = "/_probe/disconnects"`.

- [ ] **Step 1: Write the test**

Create `tests/conformance/test_integration_e3.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""E3 on a real worker: abort latency through the front door, and shared fate."""

import json
import os
import signal
import socket
import statistics
import tempfile
import time
from pathlib import Path

import httpx
import pytest

from tests.conformance.live import (
    API_KEY,
    MODEL_ID,
    LiveServer,
    child_pids,
    live_pair,
    start_server,
    wait_gone,
)
from tests.conformance.native_bin import native_binary
from tests.conformance.tiny_model import build_tiny_model

RUNS = 50
MEDIAN_SLACK_MS = 10.0
KILL_SECONDS = 2.0


@pytest.fixture(scope="module")
def probed():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(
            Path(directory), front_door, module="tests.conformance.probe_serve"
        ) as pair,
    ):
        yield pair


def stream_request(port: int) -> bytes:
    body = json.dumps(
        {
            "model": MODEL_ID,
            "messages": [{"role": "user", "content": "hello world"}],
            "max_tokens": 4096,
            "temperature": 0,
            "stream": True,
        }
    ).encode()
    head = (
        "POST /v1/chat/completions HTTP/1.1\r\n"
        f"host: 127.0.0.1:{port}\r\n"
        f"authorization: Bearer {API_KEY}\r\n"
        "content-type: application/json\r\n"
        f"content-length: {len(body)}\r\n\r\n"
    )
    return head.encode() + body


def close_delay(server: LiveServer, probe: httpx.Client, seen: int) -> int:
    """Close one generating stream; return ns until the app saw http.disconnect."""
    with socket.create_connection(("127.0.0.1", server.port)) as client:
        client.sendall(stream_request(server.port))
        received = b""
        # The first chunk carries the role; this one carries a generated token.
        while b'"delta":{"content":"' not in received:
            chunk = client.recv(65536)
            assert chunk, received
            received += chunk
        assert received.startswith(b"HTTP/1.1 200 "), received
        closed = time.monotonic_ns()
    times = probe.get("/_probe/disconnects", params={"after": seen}).json()
    assert len(times) == seen + 1
    return times[-1] - closed


def delays(server: LiveServer) -> list[int]:
    with httpx.Client(base_url=server.base_url, timeout=60) as probe:
        return [close_delay(server, probe, seen) for seen in range(RUNS)]


def test_closing_a_stream_reaches_the_app_as_fast_through_the_front_door(
    probed, record_property
):
    direct, door = probed
    direct_ns, door_ns = delays(direct), delays(door)
    direct_ms = statistics.median(direct_ns) / 1e6
    door_ms = statistics.median(door_ns) / 1e6
    record_property("median_direct_ms", f"{direct_ms:.3f}")
    record_property("median_front_door_ms", f"{door_ms:.3f}")
    report = f"medians over {RUNS} runs: direct {direct_ms:.3f} ms, front door {door_ms:.3f} ms"
    assert min(direct_ns + door_ns) > 0, report
    assert abs(door_ms - direct_ms) <= MEDIAN_SLACK_MS, report


def test_kill_9_of_the_front_door_ends_the_worker(record_property):
    front_door = native_binary("omlx-server")
    with tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory:
        models = Path(directory) / "models"
        build_tiny_model(models)
        server = start_server(Path(directory), models, front_door=front_door)
        try:
            server.wait_ready()
            children = child_pids(server.pid)
            assert server.worker_pid in children
            killed = time.monotonic()
            os.kill(server.pid, signal.SIGKILL)
            gone = wait_gone(server.worker_pid, KILL_SECONDS)
            elapsed_ms = (time.monotonic() - killed) * 1000
            record_property("worker_gone_ms", f"{elapsed_ms:.0f}")
            assert gone, (
                f"worker alive {KILL_SECONDS} s after kill -9 of the front door"
            )
            assert server.process.wait(timeout=KILL_SECONDS) == -signal.SIGKILL
            assert [pid for pid in children if not wait_gone(pid, KILL_SECONDS)] == []
        finally:
            server.stop()
```

- [ ] **Step 2: Run it to verify it fails**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e3.py 2>&1 | grep -E "passed|failed|error"`
Expected: `1 passed, 1 error` (the probe module does not exist, so the probed direct server exits at start and the module fixture errors in `wait_ready` with `omlx serve exited with 1:` and the log line `No module named tests.conformance.probe_serve`; the `kill -9` test does not need the probe and passes).

- [ ] **Step 3: Write the probe launcher**

Create `tests/conformance/probe_serve.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""``omlx.cli`` with a probe that records when the app receives ``http.disconnect``.

Run as ``python -m tests.conformance.probe_serve serve ...`` with the arguments
of ``omlx serve``. Every ASGI app that uvicorn loads in this process, the
direct server and the worker behind the front door alike, is wrapped in
``DisconnectProbe``. ``GET /_probe/disconnects?after=N`` answers once more than
``N`` disconnects of ``/v1/chat/completions`` requests have been seen, with the
``CLOCK_MONOTONIC`` time in nanoseconds of each, as a JSON list.
"""

import asyncio
import json
import time
from urllib.parse import parse_qs

import uvicorn

from omlx.cli import main

PROBE_PATH = "/_probe/disconnects"
WATCHED_PATH = "/v1/chat/completions"


class DisconnectProbe:
    """ASGI middleware that timestamps ``http.disconnect`` for watched requests."""

    def __init__(self, app) -> None:
        self.app = app
        self.times: list[int] = []
        self.changed = asyncio.Condition()

    async def __call__(self, scope, receive, send) -> None:
        if scope["type"] != "http":
            await self.app(scope, receive, send)
        elif scope["path"] == PROBE_PATH:
            await self.answer(scope, send)
        elif scope["path"] == WATCHED_PATH:
            await self.app(scope, self.watch(receive), send)
        else:
            await self.app(scope, receive, send)

    def watch(self, receive):
        async def watched():
            message = await receive()
            if message["type"] == "http.disconnect":
                self.times.append(time.monotonic_ns())
                async with self.changed:
                    self.changed.notify_all()
            return message

        return watched

    async def answer(self, scope, send) -> None:
        query = parse_qs(scope["query_string"].decode("ascii"))
        after = int(query.get("after", ["0"])[0])
        async with self.changed:
            await self.changed.wait_for(lambda: len(self.times) > after)
        body = json.dumps(self.times).encode()
        await send(
            {
                "type": "http.response.start",
                "status": 200,
                "headers": [(b"content-type", b"application/json")],
            }
        )
        await send({"type": "http.response.body", "body": body})


_load = uvicorn.Config.load


def _load_with_probe(config: uvicorn.Config) -> None:
    _load(config)
    config.loaded_app = DisconnectProbe(config.loaded_app)


if __name__ == "__main__":
    uvicorn.Config.load = _load_with_probe
    main()
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `python -m pytest -p no:cacheprovider -n 0 -q -o junit_family=xunit1 --junitxml=/tmp/e3.xml tests/conformance/test_integration_e3.py 2>&1 | grep -E "passed|failed"; grep -o '<property [^>]*>' /tmp/e3.xml; rm /tmp/e3.xml`
Expected: `2 passed` (about 25 s) and three property lines, for example `<property name="median_direct_ms" value="0.665" />`, `<property name="median_front_door_ms" value="0.903" />`, `<property name="worker_gone_ms" value="55" />` (values vary; the medians must differ by at most 10 ms and `worker_gone_ms` must be under 2000).

Run: `ps -eo stat=,args= | grep -E "omlx-server|omlx.cli serve|probe_serve" | grep -v -E "^Z|grep"; ls /tmp | grep -c "^live"`
Expected: no process line, and `0`. (A worker orphaned by a test that kills its front door is reparented to PID 1 and may show for a moment as a zombie `[omlx-server] <defunct>`, the worker's process title; zombies are excluded because they no longer run.)

Run: `ruff check tests/conformance/probe_serve.py tests/conformance/test_integration_e3.py && ruff format --check tests/conformance/probe_serve.py tests/conformance/test_integration_e3.py`
Expected: `All checks passed!` and `2 files already formatted`.

- [ ] **Step 5: Commit**

```bash
git add tests/conformance/probe_serve.py tests/conformance/test_integration_e3.py
git commit -m "test: measure abort latency and shared fate on a live worker"
```

End the message with your session's attribution trailer lines.

### Task 6: Official clients through the front door

**Model:** sonnet
**Chain:** live
**Depends on:** 2

Scope item 7 and exit criterion F5 (design D5). The official clients are a consumer that does not share the server's types, so a schema mistake cannot hide behind them. The Python `openai` and `anthropic` packages are not installed in the reference environment and are not project dependencies, so this check runs only under node: the TypeScript packages `openai` 7.72.0 and `@anthropic-ai/sdk` 1.20.0, pinned with all their transitive packages by a committed `package-lock.json`. `check.ts` runs with node's built-in type stripping (node 22.18 and later; this machine has 22.23.5), so no TypeScript compiler is a dependency; it uses only erasable syntax. It drives one server: the model list, chat completions unary and streamed (with usage), Anthropic messages unary and streamed, all greedy with 8 tokens, and prints what a caller observes as one JSON document. The pytest copies the three files into a temporary directory, installs with `npm ci` there (so no `node_modules` is left in the worktree; `tests/conformance/sdk/.gitignore` covers a manual install), runs the check against the direct server and through the front door, and requires equal documents with the exact finish reasons and token counts. It skips with the reason `node and npm are not installed` when either is missing, and fails when `npm ci` or the check fails.

`@anthropic-ai/sdk` 1.20.0 no longer declares `temperature` in its request types, but sends any body field it is given and the server reads it; without it the server's default temperature (1.0) would sample and the two servers would disagree. `check.ts` therefore spreads a separately typed `greedy` object into the two Anthropic requests. In planning, `check.ts` type-checked with `tsc --strict` (TypeScript 5.9, `--module nodenext`) apart from the expected `Cannot find name 'process'` (no `@types/node`); type-checking is not part of the gate.

**Files:**
- Create: `tests/conformance/sdk/package.json`
- Create: `tests/conformance/sdk/package-lock.json`
- Create: `tests/conformance/sdk/check.ts`
- Create: `tests/conformance/sdk/.gitignore`
- Create: `tests/conformance/test_integration_sdk.py`

**Interfaces:**
- Consumes: from Task 2, `tests.conformance.live.API_KEY`, `MODEL_ID`, `LiveServer` (`.base_url`), `live_pair(directory, front_door) -> ContextManager[tuple[LiveServer, LiveServer]]`; `tests.conformance.native_bin.native_binary(crate) -> Path`.
- Produces: the F5 gate, `tests/conformance/test_integration_sdk.py` (1 test); `node check.ts BASE_URL API_KEY MODEL` (run inside an installed copy of `tests/conformance/sdk`) prints one line of JSON with the keys `models`, `chat`, `chat_stream`, `messages`, `messages_stream`.

- [ ] **Step 1: Write the test**

Create `tests/conformance/test_integration_sdk.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The official OpenAI and Anthropic clients see the same answers through the front door.

The clients are the TypeScript packages pinned in ``tests/conformance/sdk``,
run with node's type stripping. The Python packages of these clients are not
dependencies of this project, so they are not used here.
"""

import json
import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest

from tests.conformance.live import API_KEY, MODEL_ID, LiveServer, live_pair
from tests.conformance.native_bin import native_binary

SDK_DIR = Path(__file__).resolve().parent / "sdk"
SDK_FILES = ("package.json", "package-lock.json", "check.ts")


@pytest.fixture(scope="module")
def sdk():
    """A temporary copy of the SDK check with its locked packages installed."""
    node, npm = shutil.which("node"), shutil.which("npm")
    if node is None or npm is None:
        pytest.skip("node and npm are not installed")
    with tempfile.TemporaryDirectory(prefix="omlx-sdk-") as directory:
        for name in SDK_FILES:
            shutil.copy(SDK_DIR / name, directory)
        install = subprocess.run(
            [npm, "ci", "--no-audit", "--no-fund"],
            cwd=directory,
            capture_output=True,
            text=True,
            timeout=600,
        )
        if install.returncode != 0:
            pytest.fail(f"npm ci failed:\n{install.stderr}", pytrace=False)
        yield node, Path(directory)


@pytest.fixture(scope="module")
def servers():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(Path(directory), front_door) as pair,
    ):
        yield pair


def observed(sdk, server: LiveServer) -> dict:
    node, directory = sdk
    result = subprocess.run(
        [node, "check.ts", server.base_url, API_KEY, MODEL_ID],
        cwd=directory,
        capture_output=True,
        text=True,
        timeout=300,
    )
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def test_official_clients_see_the_same_answers_through_the_front_door(sdk, servers):
    direct, door = servers
    expected = observed(sdk, direct)
    assert observed(sdk, door) == expected
    text = expected["chat"]["text"]
    assert len(text.split()) == 8
    assert expected == {
        "models": [MODEL_ID],
        "chat": {"text": text, "finish_reason": "length", "usage": [6, 8]},
        "chat_stream": {"text": text, "finish_reason": "length", "usage": [6, 8]},
        "messages": {"text": text, "stop_reason": "max_tokens", "usage": [6, 8]},
        "messages_stream": {"text": text, "stop_reason": "max_tokens"},
    }
```

- [ ] **Step 2: Run it to verify it fails**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_sdk.py 2>&1 | grep -E "passed|failed|error"`
Expected: `1 error in ...` (the `sdk` fixture cannot copy `tests/conformance/sdk/package.json`: `FileNotFoundError`).

- [ ] **Step 3: Pin the clients**

Create `tests/conformance/sdk/package.json`:

```json
{
  "name": "omlx-sdk-conformance",
  "private": true,
  "type": "module",
  "dependencies": {
    "@anthropic-ai/sdk": "1.20.0",
    "openai": "7.72.0"
  }
}
```

Create `tests/conformance/sdk/package-lock.json` with exactly this content (it is what `npm install` wrote for the `package.json` above with npm 10.9.9 on 2026-12-11; do not regenerate it, `npm ci` installs from it):

```json
{
  "name": "omlx-sdk-conformance",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "name": "omlx-sdk-conformance",
      "dependencies": {
        "@anthropic-ai/sdk": "1.20.0",
        "openai": "7.72.0"
      }
    },
    "node_modules/@anthropic-ai/sdk": {
      "version": "1.20.0",
      "resolved": "https://registry.npmjs.org/@anthropic-ai/sdk/-/sdk-1.20.0.tgz",
      "integrity": "sha512-+PVwSJ2XXWG53wqqq0Wqr2s45t3Pk3vqAFvHLuAEJbjyw0kCZwwJcvBZZ8QGRUWv+5D2yn3T9N2rCUBTnoWESA==",
      "license": "Apache-2.0",
      "dependencies": {
        "@opentelemetry/api": "^1.4.1",
        "json-schema-to-ts": "^3.1.1",
        "standardwebhooks": ">=1.0.0 <1.4.0"
      },
      "bin": {
        "anthropic-ai-sdk": "bin/cli"
      },
      "peerDependencies": {
        "zod": "^3.25.0 || ^4.0.0"
      },
      "peerDependenciesMeta": {
        "zod": {
          "optional": true
        }
      }
    },
    "node_modules/@babel/runtime": {
      "version": "7.29.17",
      "resolved": "https://registry.npmjs.org/@babel/runtime/-/runtime-7.29.17.tgz",
      "integrity": "sha512-CvlZdpED5dsu21yK0DfpXksJWt1zeW09lY49hp7P9cA5Qedx/QkwEs1PfluSJjijH9i94oT9LmtgGWlPY8ISzw==",
      "license": "MIT",
      "engines": {
        "node": ">=6.9.0"
      }
    },
    "node_modules/@opentelemetry/api": {
      "version": "1.10.0",
      "resolved": "https://registry.npmjs.org/@opentelemetry/api/-/api-1.10.0.tgz",
      "integrity": "sha512-lMkyes8iHrG+mk6WH7X70MdCLI2RS0FwNBY1PyQ8UemaijE2m5mv5A0Niy3HtbYTFrgkUEQjFMXmSAk2hQDuPQ==",
      "license": "Apache-2.0",
      "engines": {
        "node": ">=8.0.0"
      }
    },
    "node_modules/@stablelib/base64": {
      "version": "1.0.1",
      "resolved": "https://registry.npmjs.org/@stablelib/base64/-/base64-1.0.1.tgz",
      "integrity": "sha512-1bnPQqSxSuc3Ii6MhBysoWCg58j97aUjuCSZrGSmDxNqtytIi0k8utUenAwTZN4V5mXXYGsVUI9zeBqy+jBOSQ==",
      "license": "MIT"
    },
    "node_modules/fast-sha256": {
      "version": "1.3.0",
      "resolved": "https://registry.npmjs.org/fast-sha256/-/fast-sha256-1.3.0.tgz",
      "integrity": "sha512-n11RGP/lrWEFI/bWdygLxhI+pVeo1ZYIVwvvPkW7azl/rOy+F3HYRZ2K5zeE9mmkhQppyv9sQFx0JM9UabnpPQ==",
      "license": "Unlicense"
    },
    "node_modules/json-schema-to-ts": {
      "version": "3.1.1",
      "resolved": "https://registry.npmjs.org/json-schema-to-ts/-/json-schema-to-ts-3.1.1.tgz",
      "integrity": "sha512-+DWg8jCJG2TEnpy7kOm/7/AxaYoaRbjVB4LFZLySZlWn8exGs3A4OLJR966cVvU26N7X9TWxl+Jsw7dzAqKT6g==",
      "license": "MIT",
      "dependencies": {
        "@babel/runtime": "^7.18.3",
        "ts-algebra": "^2.0.0"
      },
      "engines": {
        "node": ">=16"
      }
    },
    "node_modules/openai": {
      "version": "7.72.0",
      "resolved": "https://registry.npmjs.org/openai/-/openai-7.72.0.tgz",
      "integrity": "sha512-/izgOUJSZyWCQSiQ5rQRVDC2MUUm7cb7+nONaInzetMQ6/XObIXceVcbNUNFqsdCY4rMYqfkpffrfgo8sZv1jg==",
      "license": "Apache-2.0",
      "engines": {
        "node": ">=22.0.0"
      },
      "peerDependencies": {
        "@aws-sdk/credential-provider-node": ">=3.972.0 <4",
        "@smithy/hash-node": ">=4.3.0 <5",
        "@smithy/signature-v4": ">=5.4.0 <6",
        "google-auth-library": ">=9.15.1 <12",
        "undici": ">=5 <9",
        "ws": "^8.21.0",
        "zod": "^3.25 || ^4.0"
      },
      "peerDependenciesMeta": {
        "@aws-sdk/credential-provider-node": {
          "optional": true
        },
        "@smithy/hash-node": {
          "optional": true
        },
        "@smithy/signature-v4": {
          "optional": true
        },
        "google-auth-library": {
          "optional": true
        },
        "undici": {
          "optional": true
        },
        "ws": {
          "optional": true
        },
        "zod": {
          "optional": true
        }
      }
    },
    "node_modules/standardwebhooks": {
      "version": "1.3.0",
      "resolved": "https://registry.npmjs.org/standardwebhooks/-/standardwebhooks-1.3.0.tgz",
      "integrity": "sha512-5W9skHjqAm2dlA9wWvglTP+oX47JX4lFXVk1aJV7+TG1snvTR4QXaVgPscEzvOw9GRreeavMwbqEeL+MGhZHCg==",
      "license": "MIT",
      "dependencies": {
        "@stablelib/base64": "^1.0.0",
        "fast-sha256": "^1.3.0"
      }
    },
    "node_modules/ts-algebra": {
      "version": "2.0.0",
      "resolved": "https://registry.npmjs.org/ts-algebra/-/ts-algebra-2.0.0.tgz",
      "integrity": "sha512-FPAhNPFMrkwz76P7cdjdmiShwMynZYN6SgOujD1urY4oNm80Ou9oMdmbR45LotcKOXoy7wSmHkRFE6Mxbrhefw==",
      "license": "MIT"
    }
  }
}
```

Create `tests/conformance/sdk/.gitignore`:

```
node_modules/
```

- [ ] **Step 4: Write the check**

Create `tests/conformance/sdk/check.ts`:

```typescript
// SPDX-License-Identifier: Apache-2.0
// Drive one oMLX server with the official OpenAI and Anthropic clients and print
// what a caller observes as one JSON document.
// Usage: node check.ts BASE_URL API_KEY MODEL
import Anthropic from "@anthropic-ai/sdk";
import OpenAI from "openai";

const [baseUrl, apiKey, model] = process.argv.slice(2);
const openai = new OpenAI({ apiKey, baseURL: `${baseUrl}/v1`, maxRetries: 0 });
const anthropic = new Anthropic({ apiKey, baseURL: baseUrl, maxRetries: 0 });
const messages = [{ role: "user" as const, content: "hello world" }];
// The 1.20 Anthropic types no longer declare temperature; the server reads it.
const greedy: object = { temperature: 0 };

const models: string[] = [];
for await (const entry of openai.models.list()) {
  models.push(entry.id);
}

const chat = await openai.chat.completions.create({
  model,
  messages,
  max_tokens: 8,
  temperature: 0,
});

let chatStreamText = "";
let chatStreamFinish: string | null = null;
let chatStreamUsage: OpenAI.CompletionUsage | null | undefined = null;
const chatStream = await openai.chat.completions.create({
  model,
  messages,
  max_tokens: 8,
  temperature: 0,
  stream: true,
  stream_options: { include_usage: true },
});
for await (const chunk of chatStream) {
  for (const choice of chunk.choices) {
    chatStreamText += choice.delta.content ?? "";
    chatStreamFinish = choice.finish_reason ?? chatStreamFinish;
  }
  chatStreamUsage = chunk.usage ?? chatStreamUsage;
}

const message = await anthropic.messages.create({
  model,
  messages,
  max_tokens: 8,
  ...greedy,
});

let messageStreamText = "";
let messageStreamStop: string | null = null;
const messageStream = await anthropic.messages.create({
  model,
  messages,
  max_tokens: 8,
  ...greedy,
  stream: true,
});
for await (const event of messageStream) {
  if (event.type === "content_block_delta" && event.delta.type === "text_delta") {
    messageStreamText += event.delta.text;
  } else if (event.type === "message_delta") {
    messageStreamStop = event.delta.stop_reason;
  }
}

const text = (blocks: Anthropic.ContentBlock[]) =>
  blocks.map((block) => (block.type === "text" ? block.text : "")).join("");

console.log(
  JSON.stringify({
    models,
    chat: {
      text: chat.choices[0].message.content,
      finish_reason: chat.choices[0].finish_reason,
      usage: [chat.usage?.prompt_tokens, chat.usage?.completion_tokens],
    },
    chat_stream: {
      text: chatStreamText,
      finish_reason: chatStreamFinish,
      usage: [chatStreamUsage?.prompt_tokens, chatStreamUsage?.completion_tokens],
    },
    messages: {
      text: text(message.content),
      stop_reason: message.stop_reason,
      usage: [message.usage.input_tokens, message.usage.output_tokens],
    },
    messages_stream: { text: messageStreamText, stop_reason: messageStreamStop },
  }),
);
```

Check the install by hand once: `cd tests/conformance/sdk && npm ci --no-audit --no-fund && npm ls --depth=0; rm -rf node_modules; cd -`
Expected: `added 9 packages in ...`, then `+-- @anthropic-ai/sdk@1.20.0` and `` `-- openai@7.72.0 ``.

- [ ] **Step 5: Run the test to verify it passes**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_sdk.py 2>&1 | grep -E "passed|failed"`
Expected: `1 passed` (about 25 s; `npm ci` needs the npm registry). In planning both servers answered `{"models":["tiny-llama"],"chat":{"text":"mike this mike mike mike charlie mike charlie","finish_reason":"length","usage":[6,8]},...}`.

Run: `PATH=$(dirname "$(command -v python)"):/usr/bin:/bin python -m pytest -p no:cacheprovider -n 0 -q -rs tests/conformance/test_integration_sdk.py 2>&1 | grep -E "SKIPPED|skipped"`
Expected (node lives outside `/usr/bin` and `/bin` on this machine; if `which node` is under `/usr/bin` on yours, skip this check): `SKIPPED [1] tests/conformance/test_integration_sdk.py:...: node and npm are not installed` and `1 skipped`.

Run: `git status --short tests/conformance/sdk; ls /tmp | grep -c omlx-sdk-`
Expected: the four new files as untracked (`?? tests/conformance/sdk/`), no `node_modules`, and `0`.

Run: `ruff check tests/conformance/test_integration_sdk.py && ruff format --check tests/conformance/test_integration_sdk.py`
Expected: `All checks passed!` and `1 file already formatted`.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/sdk/package.json tests/conformance/sdk/package-lock.json tests/conformance/sdk/check.ts tests/conformance/sdk/.gitignore tests/conformance/test_integration_sdk.py
git commit -m "test: drive the official OpenAI and Anthropic clients through the front door"
```

End the message with your session's attribution trailer lines.

### Task 7: Route-table coverage of the OpenAPI snapshot

**Model:** haiku
**Chain:** docs
**Depends on:** none

Scope item 6 and exit criterion F4. Design B2 freezes the public surface as the committed OpenAPI snapshot (`tests/conformance/goldens/http/openapi.json`, track B); design B3 makes route ownership a table (`native/crates/omlx-server/src/route_table.rs`, track A, generated from the Python app by `tests/test_front_door_routes.py`). This task adds the check that ties the two: every operation (method and path template) of the snapshot has a rule in the table, and every rule has an owner. The table writes FastAPI templates (`/v1/models/{model_id:path}`); OpenAPI drops the converter (`/v1/models/{model_id}`), so the comparison drops it too. Rules are built by `const fn r(...)`, which sets `default: Owner::Python`; the test reads that owner and checks that its row pattern matches every `r(Method::...)` line, so a row the regex misses cannot pass silently. A third test shows that a missing rule is reported by name. At `31615f3` the snapshot has 151 operations on 142 paths and the table 161 rules (it also lists `HEAD` rules and routes outside the schema).

**Files:**
- Create: `tests/conformance/test_integration_routes.py`

**Interfaces:**
- Consumes: the committed `tests/conformance/goldens/http/openapi.json`; `native/crates/omlx-server/src/route_table.rs` rows of the form `    r(Method::GET, "/v1/models", G::Models),` and the `default: Owner::Python,` line of its `const fn r`.
- Produces: the F4 gate (3 tests).

- [ ] **Step 1: Write the test**

Create `tests/conformance/test_integration_routes.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Every operation of the OpenAPI snapshot has an owner in the front door's route table."""

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SNAPSHOT = ROOT / "tests/conformance/goldens/http/openapi.json"
TABLE = ROOT / "native/crates/omlx-server/src/route_table.rs"

HTTP_METHODS = ("get", "put", "post", "delete", "options", "head", "patch", "trace")
RULE = re.compile(r'^\s*r\(Method::([A-Z]+), "([^"]+)", G::\w+\),$', re.M)
DEFAULT_OWNER = re.compile(r"default: Owner::(\w+),")
CONVERTER = re.compile(r"\{(\w+):\w+\}")


def operations() -> set[tuple[str, str]]:
    """(METHOD, path template) for every operation of the snapshot."""
    spec = json.loads(SNAPSHOT.read_text(encoding="utf-8"))
    return {
        (method.upper(), path)
        for path, item in spec["paths"].items()
        for method in item
        if method in HTTP_METHODS
    }


def rules() -> set[tuple[str, str]]:
    """(METHOD, path template) for every rule; FastAPI converters dropped as OpenAPI does."""
    return {
        (method, CONVERTER.sub(r"{\1}", pattern))
        for method, pattern in RULE.findall(TABLE.read_text(encoding="utf-8"))
    }


def unowned(wanted: set[tuple[str, str]], owned: set[tuple[str, str]]) -> list[str]:
    return sorted(f"{method} {path}" for method, path in wanted - owned)


def test_every_openapi_operation_has_a_rule():
    found = operations()
    assert len(found) == 151
    assert unowned(found, rules()) == []


def test_rules_carry_an_owner():
    text = TABLE.read_text(encoding="utf-8")
    assert DEFAULT_OWNER.findall(text) == ["Python"]
    assert len(RULE.findall(text)) == text.count("    r(Method::")


def test_a_missing_rule_is_reported():
    owned = rules() - {("POST", "/v1/chat/completions")}
    assert unowned(operations(), owned) == ["POST /v1/chat/completions"]
```

If the snapshot was regenerated after `31615f3` with a different number of operations, take the count from `python -c "import json; s = json.load(open('tests/conformance/goldens/http/openapi.json')); print(sum(m in ('get','put','post','delete','options','head','patch','trace') for p in s['paths'].values() for m in p))"` and put it in `test_every_openapi_operation_has_a_rule`.

- [ ] **Step 2: Run it**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_routes.py 2>&1 | grep -E "passed|failed"`
Expected: `3 passed`. This gate checks files that already exist, so it passes at once; `test_a_missing_rule_is_reported` shows that a missing rule fails it.

Run: `ruff check tests/conformance/test_integration_routes.py && ruff format --check tests/conformance/test_integration_routes.py`
Expected: `All checks passed!` and `1 file already formatted`.

- [ ] **Step 3: Commit**

```bash
git add tests/conformance/test_integration_routes.py
git commit -m "test: check that every OpenAPI operation has a route owner"
```

End the message with your session's attribution trailer lines.

### Task 8: Native README, golden-weight negation, `conformance` target

**Model:** sonnet
**Chain:** docs
**Depends on:** 7

Scope item 8 and the two small repository chores of the track. `docs/native/README.md` says what is native today, how to build it (`make native`), how to switch the front door on and back, the exit gates E1 to E9 with their commands, the integration checks of this track, and the regeneration command of every golden family. The commands were collected from the exit records of tracks A to E (`.superpowers/sdd/*/exit*.md`) and the extractor docstrings. The root `.gitignore` excludes `*.safetensors`; the two tiny checkpoints of the engine goldens (`tests/conformance/goldens/unit/engine/{model,model_untied}/model.safetensors`) were force-added by track E, so a regeneration would leave them unstaged without notice. One negation line, next to the existing one for the prefill fixtures, fixes that. `make conformance` runs the Rust tests of the default crates and the Python conformance tests.

The README names test files that Tasks 1 to 6 (chain `live`) create; the two chains merge before the exit check, so the names are written as they will exist.

**Files:**
- Create: `docs/native/README.md`
- Modify: `.gitignore` (after the line `!tests/fixtures/prefill_contract/*/model/model.safetensors`)
- Modify: `Makefile` (the `.PHONY` line and a new target at the end)

**Interfaces:**
- Consumes: nothing from other tasks.
- Produces: `make conformance`; `docs/native/README.md`.

- [ ] **Step 1: Show that the engine golden weights are ignored**

Run: `git check-ignore --no-index -v tests/conformance/goldens/unit/engine/model/model.safetensors tests/conformance/goldens/unit/engine/model_untied/model.safetensors`
Expected: two lines, each `.gitignore:86:*.safetensors	tests/conformance/goldens/unit/engine/.../model.safetensors` (the line number may differ). `--no-index` is needed because the files are tracked; without it `git check-ignore` reports nothing for them.

- [ ] **Step 2: Add the negation**

In `.gitignore`, directly after the line

```
!tests/fixtures/prefill_contract/*/model/model.safetensors
```

insert

```
# Tiny checkpoints of the native engine goldens.
!tests/conformance/goldens/unit/engine/*/model.safetensors
```

Run: `git check-ignore --no-index -v tests/conformance/goldens/unit/engine/model/model.safetensors tests/conformance/goldens/unit/engine/model_untied/model.safetensors`
Expected: two lines naming the new negation, `.gitignore:92:!tests/conformance/goldens/unit/engine/*/model.safetensors	tests/conformance/goldens/unit/engine/model/model.safetensors` and the same for `model_untied` (line number may differ). Then `git check-ignore --no-index -q some/other/model.safetensors; echo $?` still prints `0` (other weights stay ignored).

- [ ] **Step 3: Add the `conformance` target**

In `Makefile`, change the `.PHONY` line from

```make
.PHONY: install install-no-kernels mcp dev dev-no-kernels kernels clean-kernels web app native
```

to

```make
.PHONY: install install-no-kernels mcp dev dev-no-kernels kernels clean-kernels web app native conformance
```

and append at the end of the file (recipe lines start with a tab):

```make

# Run the differential gates of the native rewrite (docs/native/README.md): the Rust tests of the
# default crates and the Python conformance tests. Needs cargo; the official-client check needs node.
conformance:
	cd native && cargo test --locked
	$(PYTHON) -m pytest -p no:cacheprovider -n 0 -q tests/conformance tests/test_ewp_host.py tests/test_worker_mode.py tests/test_front_door_routes.py tests/test_front_door_setting.py tests/test_front_door_plugin.py
```

Run: `make -n conformance`
Expected:

```
cd native && cargo test --locked
python3 -m pytest -p no:cacheprovider -n 0 -q tests/conformance tests/test_ewp_host.py tests/test_worker_mode.py tests/test_front_door_routes.py tests/test_front_door_setting.py tests/test_front_door_plugin.py
```

(Do not run the target here: the orchestrator runs the suites after the merge.)

- [ ] **Step 4: Write the README**

Create `docs/native/README.md`:

````markdown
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
official-client check needs `node` and `npm` and the npm registry.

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
| The official `openai` and `@anthropic-ai/sdk` clients get the same answers through the front door | `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_sdk.py` |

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
| Route table `native/crates/omlx-server/src/route_table.rs` | `PYTHONPATH=apps/omlx-web python -m tests.test_front_door_routes` | `tests/test_front_door_routes.py` |

The engine goldens include two tiny `model.safetensors` files; `.gitignore` excludes `*.safetensors` and lets these
two through. The live exchanges of E2 and the client checks are recorded at run time and never committed, because
generated text depends on the MLX device.
````

Check every path the README names exists or is created by this plan: `for p in native/crates/omlx-server native/crates/omlx-ewp native/crates/omlx-conform native/crates/omlx-config native/crates/omlx-auth native/crates/omlx-web native/crates/omlx-parse native/engine native/crates/omlx-engine-sys native/crates/omlx-engine docs/ewp docs/superpowers/specs/2026-12-10-native-rewrite-design.md tests/conformance/extract/engine_oracle.py tests/conformance/test_recorder.py tests/test_front_door_routes.py tests/conformance/via_front_door.py tests/conformance/test_extract_settings.py tests/conformance/test_extract_session_tokens.py tests/conformance/test_extract_web_shells.py tests/conformance/test_extract_thinking.py tests/conformance/test_extract_tool_calls.py tests/conformance/test_extract_stream_filter.py tests/conformance/test_extract_engine_oracle.py; do test -e "$p" || echo "missing $p"; done`
Expected: no output. (`tests/conformance/test_integration_*.py` come from chain `live` and are checked in the exit task.)

- [ ] **Step 5: Commit**

```bash
git add docs/native/README.md .gitignore Makefile
git commit -m "docs: describe the native layers, their gates and goldens"
```

End the message with your session's attribution trailer lines.

### Task 9: Dependency cleanup

**Model:** sonnet
**Chain:** deps
**Depends on:** none

Scope item 9. The crate manifests were written before the code, and several dependencies were never used; `full` feature sets pull in code nobody calls. This task removes from each crate manifest the dependencies its code does not use, moves dependencies used only by tests to `[dev-dependencies]`, removes from `[workspace.dependencies]` every entry no crate declares any more, and narrows the feature sets of `tokio`, `hyper`, `hyper-util`, `nix` and `tracing-subscriber` to what the code uses. Nothing in `src/` changes.

The list below was found by grepping every crate for each dependency (`grep -rlw <crate_name> src build.rs`, with `-` written `_`) at `33fea43`, then re-checked on `31615f3` (the merge of the second front-door fix wave, which made `omlx-server` use `tokio_util::sync::CancellationToken` and its tests use `nix::unistd::mkfifo`, `nix::sys::stat` and `tokio::fs`), and confirmed by building and testing the whole workspace, engine crates included, after the change: every `cargo test --workspace` result line `ok`, clippy and fmt clean. If the branch moved again before this task runs, Step 1 re-checks each removal against the code as it is; a dependency that is used by then stays, and a feature the new code needs is added back (the compiler names it).

Running this task changes `native/Cargo.lock` (cargo rewrites it on the first build). Never stage the lockfile: the orchestrator refreshes and commits it after merging. Until then `cargo build --locked` fails in this worktree, so this task verifies with plain `cargo build` and `cargo test`.

**Files:**
- Modify: `native/Cargo.toml` (`[workspace.dependencies]` only)
- Modify: `native/crates/omlx-auth/Cargo.toml`, `native/crates/omlx-config/Cargo.toml`, `native/crates/omlx-conform/Cargo.toml`, `native/crates/omlx-engine/Cargo.toml`, `native/crates/omlx-ewp/Cargo.toml`, `native/crates/omlx-parse/Cargo.toml`, `native/crates/omlx-server/Cargo.toml`, `native/crates/omlx-web/Cargo.toml` (dependency tables only)

**Interfaces:**
- Consumes: nothing from other tasks.
- Produces: smaller manifests; no API change.

- [ ] **Step 1: Re-check that the dependencies to remove are unused**

Run from the worktree root:

```bash
cd native
for pair in omlx-auth:serde omlx-config:serde omlx-config:serde_json omlx-config:libc omlx-config:tempfile \
  omlx-conform:futures_util omlx-conform:hyper omlx-conform:hyper_util omlx-conform:indexmap omlx-conform:similar \
  omlx-conform:thiserror omlx-conform:tokio_util omlx-engine:serde omlx-engine:serde_json omlx-ewp:http_body \
  omlx-ewp:tokio_util omlx-ewp:tracing omlx-parse:aho_corasick omlx-parse:memchr omlx-parse:serde \
  omlx-server:omlx_config omlx-server:omlx_ewp omlx-server:futures_util omlx-server:libc omlx-server:serde \
  omlx-server:serde_json omlx-server:tower omlx-web:serde; do
  c=${pair%%:*}; d=${pair#*:}
  grep -rlw "$d" crates/$c/src crates/$c/build.rs 2>/dev/null | sed "s/^/$pair used in /"
done
for pair in omlx-config:similar omlx-parse:proptest omlx-web:similar; do
  c=${pair%%:*}; d=${pair#*:}
  grep -rlw "$d" crates/$c --include=*.rs | sed "s/^/$pair used in /"
done
cd ..
```

Expected: no output. (`tempfile` of `omlx-config`, `serde_json` of `omlx-engine` and `futures-util` of `omlx-server` are used by tests only; they move to `[dev-dependencies]`, so only their use in `src` is checked. `tokio-util` of `omlx-server` is used since `31615f3` and is not in the list.) If a line is printed because the code changed after `31615f3`, keep that dependency where it is and leave it out of Step 2; say so in the task report.

- [ ] **Step 2: Edit the crate manifests**

In each file, delete the listed lines from the named table (each line has the form `<name>.workspace = true`) and add the listed lines to `[dev-dependencies]`, creating that table at the end of the file if the crate has none. Keep every other line and the order of the remaining lines.

| Manifest | Delete from `[dependencies]` | Delete from `[dev-dependencies]` | Add to `[dev-dependencies]` |
|---|---|---|---|
| `native/crates/omlx-auth/Cargo.toml` | `serde` | | |
| `native/crates/omlx-config/Cargo.toml` | `serde`, `serde_json`, `libc`, `tempfile` | `similar` | `tempfile` |
| `native/crates/omlx-conform/Cargo.toml` | `futures-util`, `hyper`, `hyper-util`, `indexmap`, `similar`, `thiserror`, `tokio-util` | | |
| `native/crates/omlx-engine/Cargo.toml` | `serde`, `serde_json` | | `serde_json` (first line of the table) |
| `native/crates/omlx-ewp/Cargo.toml` | `http-body`, `tokio-util`, `tracing` | | |
| `native/crates/omlx-parse/Cargo.toml` | `aho-corasick`, `memchr`, `serde` | `proptest` (then delete the empty `[dev-dependencies]` header and the blank line before it) | |
| `native/crates/omlx-server/Cargo.toml` | `omlx-config`, `omlx-ewp`, `futures-util`, `libc`, `serde`, `serde_json`, `tower` | | `futures-util` (first line of the table) |
| `native/crates/omlx-web/Cargo.toml` | `serde` | `similar` | |

After the edit, the dependency tables at `31615f3` plus this change read:

- `omlx-auth` `[dependencies]`: `base64, hmac, sha1, sha2, subtle, serde_json, thiserror`
- `omlx-config` `[dependencies]`: `indexmap, thiserror`; `[dev-dependencies]`: `tempfile`
- `omlx-conform` `[dependencies]`: `omlx-ewp`, blank line, `anyhow, axum, base64, bytes, clap, http, http-body-util, jsonschema, regex, serde, serde_json, tokio`; `[dev-dependencies]`: `tempfile`
- `omlx-engine` `[dependencies]`: `omlx-engine-sys, thiserror`; `[dev-dependencies]`: `serde_json, tempfile`
- `omlx-ewp` `[dependencies]`: `bytes, futures-util, http, http-body-util, percent-encoding, hyper, hyper-util, serde, serde_json, thiserror, tokio, axum`; `[dev-dependencies]`: `tempfile, jsonschema`
- `omlx-parse` `[dependencies]`: `indexmap, jsonschema, regex, serde_json, thiserror`; no `[dev-dependencies]`
- `omlx-server` `[dependencies]`: `anyhow, bytes, clap, http, http-body, http-body-util, hyper, hyper-util, nix, percent-encoding, pin-project-lite, rustls, rustls-pki-types, thiserror, tokio, tokio-rustls, tokio-util, tracing, tracing-subscriber`; `[dev-dependencies]`: `futures-util, axum, rcgen, tempfile, tokio-tungstenite`
- `omlx-web` `[dependencies]`: `minijinja, serde_json, thiserror, indexmap`; `[dev-dependencies]`: `sha2`
- `omlx-engine-sys` is unchanged.

- [ ] **Step 3: Edit `[workspace.dependencies]`**

In `native/Cargo.toml`, replace the whole `[workspace.dependencies]` table (from its header to the blank line before `[profile.dev]`) with:

```toml
[workspace.dependencies]
omlx-engine-sys = { path = "crates/omlx-engine-sys" }
omlx-ewp = { path = "crates/omlx-ewp" }

anyhow = "1.0"
axum = { version = "0.8", features = ["ws"] }
base64 = "0.23"
bytes = "1.12"
clap = { version = "4.6", features = ["derive"] }
cmake = "0.1"
futures-util = "0.3"
hmac = "0.13"
http = "1.6"
http-body = "1.1"
http-body-util = "0.1"
hyper = { version = "1.13", features = ["client", "http1", "server"] }
hyper-util = { version = "0.1", features = ["tokio"] }
indexmap = { version = "2.14", features = ["serde"] }
jsonschema = { version = "0.65", default-features = false }
libc = "0.2"
minijinja = { version = "3.1", features = ["json", "preserve_order", "loop_controls", "urlencode"] }
nix = { version = "0.32", features = ["fs", "signal"] }
percent-encoding = "2.3"
pin-project-lite = "0.2"
rcgen = "0.14"
regex = "1.13"
rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12", "logging"] }
rustls-pki-types = "1.16"
serde = { version = "1.0", features = ["derive"] }
serde_json = { version = "1.0", features = ["preserve_order"] }
sha1 = "0.11"
sha2 = "0.11"
subtle = "2.6"
tempfile = "3.27"
thiserror = "2.0"
tokio = { version = "1.54", features = ["fs", "io-util", "macros", "net", "process", "rt-multi-thread", "signal", "sync", "time"] }
tokio-rustls = { version = "0.26", default-features = false, features = ["ring", "tls12", "logging"] }
tokio-tungstenite = "0.30"
tokio-util = "0.7"
tracing = "0.1"
tracing-subscriber = "0.3"
```

This removes the path entries of `omlx-auth`, `omlx-config`, `omlx-parse`, `omlx-web` (no crate depends on them) and `aho-corasick`, `memchr`, `proptest`, `similar`, `tower`, `tower-http`, `url`; it narrows `hyper` from `full` to `client, http1, server`, `hyper-util` from `full` to `tokio`, `tokio` from `full` to the nine features the code and tests use, `nix` to `fs, signal`, `tokio-util` to no extra feature (only `sync::CancellationToken` is used), and drops the unused `env-filter` feature of `tracing-subscriber`. Every other entry is unchanged. If Step 1 kept a dependency, keep its workspace entry too.

Run: `cd native && used=$(cat crates/*/Cargo.toml | grep -oE "^[a-z0-9_-]+\.workspace = true" | sed 's/\.workspace = true//' | sort -u); for d in $(sed -n '/^\[workspace.dependencies\]/,/^\[profile/p' Cargo.toml | grep -oE "^[a-z0-9_-]+ =" | sed 's/ =//'); do echo "$used" | grep -qx "$d" || echo "unused: $d"; done; cd ..`
Expected: no output (every workspace entry is declared by some crate).

- [ ] **Step 4: Build and test the whole workspace**

Run: `cd native && export MLX_ROOT="$(python -c 'import mlx.core, pathlib; print(pathlib.Path(mlx.core.__file__).parent)')" && CARGO_BUILD_JOBS=2 cargo build --workspace --all-targets 2>&1 | grep -E "^(error|warning)|Finished"`
Expected: `Finished ...` and no `error` or `warning` line. Plain `cargo build`, not `--locked`: the lockfile is refreshed by the orchestrator. If the build fails with an unresolved item behind a feature (for example ``could not find `graceful` in `server` `` from code the fix wave added), add exactly the feature the error names to that workspace entry and build again; report it.

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test --workspace 2>&1 | grep -E "^test result" | grep -vc "^test result: ok"`
Expected: `0` (every result line `ok`, the engine crates included because `MLX_ROOT` is exported).

Run: `cd native && cargo build 2>&1 | tail -1` in a shell without `MLX_ROOT`
Expected: `Finished ...` (the default members still need no MLX).

Run: `cd native && cargo fmt --check && CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets -- -D warnings 2>&1 | tail -1`
Expected: no fmt output, and `Finished ...`.

Run: `git status --short`
Expected: the nine edited manifests and ` M native/Cargo.lock`; nothing else.

- [ ] **Step 5: Commit**

```bash
git add native/Cargo.toml native/crates/omlx-auth/Cargo.toml native/crates/omlx-config/Cargo.toml native/crates/omlx-conform/Cargo.toml native/crates/omlx-engine/Cargo.toml native/crates/omlx-ewp/Cargo.toml native/crates/omlx-parse/Cargo.toml native/crates/omlx-server/Cargo.toml native/crates/omlx-web/Cargo.toml
git commit -m "build: drop unused native dependencies and narrow feature sets"
```

Do not add `native/Cargo.lock`. End the message with your session's attribution trailer lines.

### Task 10: Exit check

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8, 9 (runs after all chains are merged and the orchestrator has refreshed `native/Cargo.lock`)

Runs the exit criteria of track F from `.superpowers/tracks.md`, F1 to F5, on the merged branch, then every exit check E1 to E9 again with the commands of `docs/native/README.md`. Results go to `.superpowers/sdd/integration/exit.md` (git-excluded); nothing is committed unless a step fails and the fix belongs to an earlier task, in which case fix it there with a `fix:` commit and rerun this task. Use the reference environment and run everything from the worktree root.

**Files:**
- Create: `.superpowers/sdd/integration/exit.md` (scratch, not committed)

**Interfaces:**
- Consumes: everything Tasks 1 to 9 produce, and the gates of tracks A to E.
- Produces: the exit record.

- [ ] **Step 1: The workspace builds from the refreshed lockfile**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo build --locked 2>&1 | tail -1 && cargo fmt --check && CARGO_BUILD_JOBS=2 cargo clippy --all-targets --locked -- -D warnings 2>&1 | tail -1`
Expected: `Finished ...`, no fmt output, `Finished ...`. If `--locked` fails, the lockfile was not refreshed after the merge of Task 9: stop and report it to the orchestrator.

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test --locked 2>&1 | grep -E "^test result" | grep -vc "^test result: ok"`
Expected: `0`.

- [ ] **Step 2: F1 (EWP mounted in worker mode, E7 on the real worker)**

Run: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_worker_app.py tests/conformance/test_integration_live.py tests/conformance/test_integration_e7.py 2>&1 | grep -E "passed|failed|skipped|error"`
Expected: `14 passed` (7 + 5 + 2), no `skipped`.

- [ ] **Step 3: F2 (E2 on the real worker)**

Run three times: `python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_e2.py 2>&1 | grep -E "passed|failed|DIFF"`
Expected: `3 passed` each time, no `DIFF` line.

- [ ] **Step 4: F3 (E3 on the real worker)**

Run: `python -m pytest -p no:cacheprovider -n 0 -q -o junit_family=xunit1 --junitxml=.superpowers/sdd/integration/e3.xml tests/conformance/test_integration_e3.py 2>&1 | grep -E "passed|failed"; grep -o '<property [^>]*>' .superpowers/sdd/integration/e3.xml`
Expected: `2 passed` and the three properties `median_direct_ms`, `median_front_door_ms` (differing by at most 10), `worker_gone_ms` (under 2000). Record the three values.

- [ ] **Step 5: F4 (route-table coverage)**

Run: `PYTHONPATH=apps/omlx-web python -m pytest -p no:cacheprovider -n 0 -q tests/conformance/test_integration_routes.py tests/test_front_door_routes.py 2>&1 | grep -E "passed|failed|skipped"`
Expected: `5 passed` (3 + 2), or `4 passed, 1 skipped` when `mlx_audio` is not installed (the skip reason of `test_table_is_the_rendered_python_routes` is the optional audio and web UI routes; record it).

- [ ] **Step 6: F5 (official clients)**

Run: `python -m pytest -p no:cacheprovider -n 0 -q -rs tests/conformance/test_integration_sdk.py 2>&1 | grep -E "passed|failed|SKIPPED"`
Expected: `1 passed`, no `SKIPPED` line (node and npm are installed on this machine, and the npm registry is reachable).

- [ ] **Step 7: Nothing is left behind**

Run: `ps -eo stat=,args= | grep -E "omlx-server|omlx.cli serve|probe_serve" | grep -v -E "^Z|grep"; ls /tmp | grep -cE "^(live|omlx-sdk-)"; git status --short`
Expected: no process line, `0`, and an empty `git status` (`node_modules` is never created in the worktree).

- [ ] **Step 8: E1 to E9 on the merged branch**

Run each command of the "Exit gates" table of `docs/native/README.md`, with `MLX_ROOT` exported as the README shows for E9 and `native/target/debug/omlx-conform` and `native/target/debug/omlx-server` built by Step 1 (`cd native && CARGO_BUILD_JOBS=2 cargo build --locked -p omlx-conform -p omlx-server` if they are missing). Expected results, from the exit records of tracks A to E after fix wave 1 (counts may have grown with the second front-door fix wave; what must hold is the criterion in the second column):

| Gate | Expected |
|---|---|
| E1 | directly `288 passed, 3 skipped`; through the front door `287 passed, 3 skipped, 1 xfailed` (the one documented exclusion `tests/test_api_auth.py::TestApiKeyLockout::test_key_endpoints_share_one_budget`; at most 5 allowed) |
| E2 | `omlx-http-replay: 261 exchanges, 0 differences, 0 not judged` and `288 passed, 3 skipped`; `tests/conformance/test_integration_e2.py` as in Step 3 |
| E3 | `cargo test -p omlx-server --test proxy closing_` reports `2 passed`; `tests/conformance/test_integration_e3.py` as in Step 4 |
| E4 | `cargo test -p omlx-web`: every result line `ok` (`renders_like_jinja2`, 36 of 36 renders) |
| E5 | `cargo test -p omlx-config`: every result line `ok` |
| E6 | `cargo test -p omlx-auth`: every result line `ok` |
| E7 | `tests/test_ewp_host.py tests/conformance/test_integration_e7.py`: no failure, no skip |
| E8 | `cargo test -p omlx-parse`: every result line `ok` |
| E9 | `ctest`: `100% tests passed, 0 tests failed out of 7`; `cargo test -p omlx-engine-sys -p omlx-engine`: every result line `ok` |

- [ ] **Step 9: Record the result**

Write `.superpowers/sdd/integration/exit.md` with the commit hash tested (`git rev-parse HEAD`), the output of every step, the E3 values, and one line per criterion: `F1: pass`, `F2: pass`, `F3: pass (median direct X ms, front door Y ms, worker gone Z ms)`, `F4: pass`, `F5: pass`, `E1` to `E9: pass`. Do not commit it.
