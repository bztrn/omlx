# SPDX-License-Identifier: Apache-2.0
"""The via_front_door plugin sends TestClient traffic through a real omlx-server."""

import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "native" / "target" / "debug" / "omlx-server"

INNER = """
import threading

from fastapi import FastAPI, Request, Response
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


@app.post("/login")
async def login(response: Response):
    response.set_cookie("session", "abc")
    return {}


@app.get("/me")
async def me(request: Request):
    return {"cookie": request.cookies.get("session"), "host": request.headers["host"]}


def test_cookies_come_back_on_the_next_request():
    client = TestClient(app)
    client.post("/login")
    assert [(c.domain, c.name, c.value) for c in client.cookies.jar] == [
        ("testserver.local", "session", "abc")
    ]
    assert client.get("/me").json()["cookie"] == "abc"


def test_the_host_header_is_the_one_the_test_sends():
    client = TestClient(app)
    seen = client.get("/me", headers={"host": "evil.example"}).json()
    assert seen == {"cookie": None, "host": "evil.example"}


released = threading.Event()


@app.get("/held")
def held():
    released.wait()
    return {"released": True}


def test_a_silent_handler_does_not_time_out():
    client = TestClient(app)
    # Direct TestClient requests ignore it; through the front door it would apply.
    client.timeout = 0.2
    threading.Timer(1.0, released.set).start()
    assert client.get("/held").json() == {"released": True}
"""

UNREPRESENTABLE = """
import re

import pytest
from fastapi import FastAPI, WebSocket
from fastapi.testclient import TestClient

app = FastAPI()


@app.get("/")
async def root():
    return {}


@app.websocket("/ws")
async def ws(websocket: WebSocket):
    await websocket.accept()
    await websocket.close()


def refused(what):
    message = f"the front-door plugin cannot represent {what}"
    return pytest.raises(pytest.fail.Exception, match=f"^{re.escape(message)}$")


def test_an_https_base_url_fails_the_test():
    with refused("an https request: the front door is reached over plain HTTP"):
        TestClient(app, base_url="https://testserver").get("/")


def test_a_client_address_fails_the_test():
    client = TestClient(app, client=("203.0.113.9", 5000))
    with refused("TestClient(client=...): the peer is the front door's connection"):
        client.get("/")


def test_websocket_connect_fails_the_test():
    with refused("websocket_connect: TestClient cannot open a real WebSocket"):
        TestClient(app).websocket_connect("/ws")
"""


def test_testclient_requests_go_through_the_binary(tmp_path):
    if not BINARY.is_file():
        pytest.skip("build it first: cd native && cargo build -p omlx-server")
    tests = tmp_path / "tests"
    tests.mkdir()
    (tests / "test_inner.py").write_text(INNER)
    (tests / "test_unrepresentable.py").write_text(UNREPRESENTABLE)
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
            str(tests),
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert "8 passed" in result.stdout, result.stdout
