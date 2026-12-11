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
