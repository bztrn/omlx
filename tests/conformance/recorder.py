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
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
from collections.abc import Generator, Iterator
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
        path.unlink()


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
        self.consumed: set[tuple[str, int]] = set()
        self.collected: set[str] = set()
        self.narrowed: set[str] = set()
        self.completed: set[str] = set()
        self.incomplete: set[str] = set()
        self.not_judged = 0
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
        shutil.rmtree(self._tmp)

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
        self.consumed.add((self.nodeid, seq))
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

    def judge_unrequested(self) -> None:
        """Report recorded exchanges of collected modules that no test requested.

        Exchanges of a test that a selection left out, or that did not pass,
        are counted as not judged.
        """
        modules = {_module(nodeid) for nodeid in self.collected}
        gone: set[str] = set()
        for test, seq in sorted(self.goldens):
            module = _module(test)
            if module not in modules:
                continue
            if test in self.completed - self.incomplete:
                if (test, seq) not in self.consumed:
                    self.differences.append(
                        f"DIFF {test}#{seq}: recorded exchange was not requested"
                    )
            elif test not in self.collected and module not in self.narrowed:
                if test not in gone:
                    gone.add(test)
                    self.differences.append(f"DIFF {test}: recorded test did not run")
            else:
                self.not_judged += 1

    def write(self) -> None:
        by_module: dict[str, list[dict[str, Any]]] = {}
        for nodeid in sorted(self.records):
            by_module.setdefault(_module(nodeid), []).extend(
                sorted(self.records[nodeid], key=lambda record: record["seq"])
            )
        self.record_dir.mkdir(parents=True, exist_ok=True)
        for module, records in by_module.items():
            text = "".join(
                json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n"
                for record in records
            )
            (self.record_dir / f"{module}.jsonl").write_text(text, encoding="utf-8")


def _module(nodeid: str) -> str:
    return Path(nodeid.split("::", 1)[0]).stem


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
    goldens.narrowed = {_module(arg) for arg in config.args if "::" in arg}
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


def pytest_itemcollected(item: pytest.Item) -> None:
    goldens = item.config.stash.get(_GOLDENS, None)
    if goldens is not None:
        goldens.collected.add(item.nodeid)


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(
    item: pytest.Item, call: pytest.CallInfo[None]
) -> Generator[None, pytest.TestReport, pytest.TestReport]:
    report = yield
    goldens = item.config.stash.get(_GOLDENS, None)
    if goldens is None:
        return report
    if not report.passed:
        goldens.incomplete.add(item.nodeid)
    elif call.when == "call":
        goldens.completed.add(item.nodeid)
    return report


def pytest_sessionfinish(session: pytest.Session) -> None:
    goldens = session.config.stash.get(_GOLDENS, None)
    if goldens is None:
        return
    goldens.uninstall()
    if goldens.record_dir is not None:
        goldens.write()
        return
    goldens.judge_unrequested()
    if goldens.differences:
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
        f"{len(goldens.differences)} differences, {goldens.not_judged} not judged"
    )


if __name__ == "__main__":
    sys.stdout.write(openapi_snapshot())
