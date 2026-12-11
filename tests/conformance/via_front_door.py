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
