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
    """A greedy chat stream that runs until the client closes it.

    ``ignore_eos`` keeps the random weights from ending it on their own, which
    would leave no pending receive to see ``http.disconnect``.
    """
    body = json.dumps(
        {
            "model": MODEL_ID,
            "messages": [{"role": "user", "content": "hello world"}],
            "max_tokens": 4096,
            "temperature": 0,
            "ignore_eos": True,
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
