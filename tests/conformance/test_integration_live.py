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
