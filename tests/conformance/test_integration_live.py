# SPDX-License-Identifier: Apache-2.0
"""The live-process helper: a real omlx serve, direct and behind the front door."""

import signal
import tempfile
import time
from pathlib import Path

import pytest

from tests.conformance import live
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


def test_caller_headers_are_merged_with_the_api_key(servers):
    for server in servers:
        sent: list[dict[str, str]] = []
        hooks = {
            "request": [lambda request, sent=sent: sent.append(dict(request.headers))]
        }
        with server.client(headers={"x-caller": "kept"}, event_hooks=hooks) as client:
            assert client.get("/v1/models").status_code == 200
        assert sent[0]["x-caller"] == "kept"
        assert sent[0]["authorization"] == f"Bearer {live.API_KEY}"
        with server.client(headers={"authorization": "Bearer wrong"}) as client:
            assert client.get("/v1/models").status_code == 401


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
        assert server.killed == []
        assert [pid for pid in {server.pid, *children} if not wait_gone(pid, 0)] == []


def test_direct_stop_is_graceful():
    with tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory:
        models = Path(directory) / "models"
        build_tiny_model(models)
        server = start_server(Path(directory), models)
        try:
            server.wait_ready()
        finally:
            status = server.stop()
        assert status == -signal.SIGTERM
        assert server.killed == []


def test_a_failed_second_start_stops_the_first_server(tmp_path, monkeypatch):
    real_start = live.start_server
    started = []

    def start_then_fail(*args, **kwargs):
        if started:
            raise RuntimeError("second start refused")
        started.append(real_start(*args, **kwargs))
        return started[0]

    monkeypatch.setattr(live, "start_server", start_then_fail)
    with (
        pytest.raises(RuntimeError, match="second start refused"),
        live.live_pair(tmp_path, native_binary("omlx-server")),
    ):
        pytest.fail("live_pair yielded")
    assert len(started) == 1
    deadline = time.monotonic() + 60
    assert wait_gone(started[0].pid, max(0.0, deadline - time.monotonic()))
    assert started[0].process.poll() is not None


def test_a_stale_binary_is_refused_before_any_server_starts(tmp_path, monkeypatch):
    def refuse(front_door, interpreter):
        return tmp_path / "omlx-server"

    def never(*args, **kwargs):
        raise AssertionError("a server was started")

    monkeypatch.setattr(live, "shadowing_binary", refuse)
    monkeypatch.setattr(live, "start_server", never)
    with (
        pytest.raises(pytest.fail.Exception, match="would be used instead"),
        live.live_pair(tmp_path, tmp_path / "built"),
    ):
        pass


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
