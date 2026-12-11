# SPDX-License-Identifier: Apache-2.0
"""The live-process helper: a real omlx serve, direct and behind the front door."""

import os
import signal
import subprocess
import sys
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
    processes,
    running,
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


def test_ps_sees_this_process_and_its_child():
    child = subprocess.Popen(
        [sys.executable, "-c", "import sys; sys.stdin.read()"], stdin=subprocess.PIPE
    )
    try:
        assert child.pid in child_pids(os.getpid())
        assert parent_pid(child.pid) == os.getpid()
        found = running(child.pid)
        assert (found.pid, found.ppid) == (child.pid, os.getpid())
        assert found.started == processes()[child.pid].started
    finally:
        child.communicate()
    with pytest.raises(ProcessLookupError):
        parent_pid(child.pid)


def test_a_zombie_counts_as_gone():
    child = subprocess.Popen([sys.executable, "-c", ""])
    try:
        assert wait_gone(child.pid, 60)
        assert processes()[child.pid].zombie
    finally:
        assert child.wait() == 0


def test_a_pid_with_another_start_time_is_not_the_process_recorded():
    started = processes()[os.getpid()].started
    assert running(os.getpid(), started) is not None
    assert running(os.getpid(), "Thu Jan  1 00:00:00 1970") is None
    assert wait_gone(os.getpid(), 0, "Thu Jan  1 00:00:00 1970")
    assert not wait_gone(os.getpid(), 0)


def ended_server(tmp_path) -> live.LiveServer:
    process = subprocess.Popen([sys.executable, "-c", ""])
    process.wait()
    return live.LiveServer(process, tmp_path, 0, True, tmp_path / "serve.log")


def test_stop_kills_a_worker_that_outlives_the_wait(tmp_path, monkeypatch):
    monkeypatch.setattr(live, "STOP_SECONDS", 0.0)
    worker = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)"])
    server = ended_server(tmp_path)
    server.worker_pid = worker.pid
    try:
        assert server.stop() == 0
    finally:
        worker.kill()
    assert server.killed == [worker.pid]
    assert worker.wait() == -signal.SIGKILL


def test_stop_never_signals_a_process_that_reused_the_worker_pid(tmp_path, monkeypatch):
    monkeypatch.setattr(live, "STOP_SECONDS", 0.0)
    stranger = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)"])
    server = ended_server(tmp_path)
    server.worker_pid = stranger.pid
    real_processes = live.processes
    calls = []

    def recorded_before_reuse():
        table = real_processes()
        if not calls:
            table[stranger.pid] = live.Process(
                stranger.pid, 1, "S", "Thu Jan  1 00:00:00 1970"
            )
        calls.append(table)
        return table

    monkeypatch.setattr(live, "processes", recorded_before_reuse)
    try:
        assert server.stop() == 0
        assert server.killed == []
        assert stranger.poll() is None
    finally:
        stranger.kill()
        stranger.wait()


def test_the_refusal_names_the_installed_file_and_a_remedy_that_works(
    tmp_path, monkeypatch
):
    installed = tmp_path / "bin" / "omlx-server"
    built = tmp_path / "target" / "omlx-server"
    monkeypatch.setattr(
        live, "shadowing_binary", lambda front_door, interpreter: installed
    )
    with pytest.raises(pytest.fail.Exception) as refused:
        live.refuse_shadowing(built)
    assert str(refused.value) == (
        f"{installed} would be used instead of {built}. Remove it before running "
        f"the live gates (rm {installed}); running `make native` again cannot "
        "help, because it installs a copy of a release build. Run `make native` "
        "afterwards if you want the installed front door back."
    )
