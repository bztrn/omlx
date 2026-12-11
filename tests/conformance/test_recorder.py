# SPDX-License-Identifier: Apache-2.0
"""Tests for the golden HTTP recorder, its replay mode and the OpenAPI snapshot."""

import json
import os
import subprocess
import sys
import tempfile
from collections.abc import Iterator
from pathlib import Path

import httpx
import pytest
from fastapi import FastAPI, Request

from tests.conformance.recorder import (
    GOLDEN_DIR,
    OPENAPI_SNAPSHOT,
    REPO_ROOT,
    openapi_snapshot,
    serve_on_uds,
)

CONFORM = REPO_ROOT / "native" / "target" / "debug" / "omlx-conform"
SAMPLE_TEST = """
from fastapi import FastAPI
from fastapi.responses import Response
from fastapi.testclient import TestClient

app = FastAPI()


@app.get("/text")
def text():
    return {"word": "hello"}


@app.get("/bytes")
def raw():
    return Response(b"\\xff\\x00", media_type="application/octet-stream")


def test_two_calls():
    with TestClient(app) as client:
        assert client.get("/text?x=1").json() == {"word": "hello"}
        assert client.get("/bytes").content == b"\\xff\\x00"
"""


@pytest.fixture
def socket_dir() -> Iterator[Path]:
    # AF_UNIX paths are limited to about 100 bytes; pytest's tmp_path can exceed that.
    with tempfile.TemporaryDirectory(prefix="rec", dir="/tmp") as directory:
        yield Path(directory)


def run_pytest(
    *args: str, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-m", "pytest", "-p", "no:cacheprovider", "-n", "0", *args],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        timeout=600,
        env=env,
    )


def test_openapi_snapshot_is_current():
    assert openapi_snapshot() == OPENAPI_SNAPSHOT.read_text(encoding="utf-8")


def test_openapi_snapshot_covers_the_public_surface():
    spec = json.loads(OPENAPI_SNAPSHOT.read_text(encoding="utf-8"))
    assert spec["info"]["version"] == "0"
    for path in ("/health", "/v1/chat/completions", "/v1/messages", "/admin/dashboard"):
        assert path in spec["paths"]
    assert not [path for path in spec["paths"] if path.startswith("/_engine/")]


def test_serve_on_uds_reports_the_testclient_peer(socket_dir):
    app = FastAPI()

    @app.get("/peer")
    async def peer(request: Request) -> list:
        return [request.client.host, request.client.port, request.url.netloc]

    socket = socket_dir / "peer.sock"
    with (
        serve_on_uds(app, socket),
        httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)), base_url="http://testserver"
        ) as client,
    ):
        assert client.get("/peer").json() == ["testclient", 50000, "testserver"]
    assert not socket.exists()


def test_record_writes_every_exchange(socket_dir):
    sample = socket_dir / "test_sample.py"
    sample.write_text(SAMPLE_TEST, encoding="utf-8")
    out = socket_dir / "out"
    result = run_pytest(
        "-p", "tests.conformance.recorder", f"--omlx-http-record={out}", str(sample)
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert "omlx-http-record: 2 exchanges" in result.stdout
    records = [
        json.loads(line)
        for line in (out / "test_sample.jsonl").read_text(encoding="utf-8").splitlines()
    ]
    assert [
        (r["seq"], r["request"]["method"], r["request"]["target"]) for r in records
    ] == [
        (0, "GET", "/text?x=1"),
        (1, "GET", "/bytes"),
    ]
    assert {r["test"].rsplit("/", 1)[-1] for r in records} == {
        "test_sample.py::test_two_calls"
    }
    assert records[0]["response"]["status"] == 200
    assert records[0]["response"]["body"] == '{"word":"hello"}'
    assert records[0]["response"]["complete"] is True
    assert ["content-type", "application/json"] in records[0]["response"]["headers"]
    assert records[1]["response"]["body_b64"] == "/wA="
    assert "body" not in records[1]["response"]


def test_record_and_replay_options_are_exclusive():
    result = run_pytest(
        "-p",
        "tests.conformance.recorder",
        "--omlx-http-record=/tmp/a",
        "--omlx-http-replay=/tmp/b",
        "--collect-only",
        "tests/conformance/test_recorder.py",
    )
    assert result.returncode == 4
    assert "choose --omlx-http-record or --omlx-http-replay" in result.stderr


def replay(
    golden_dir: Path, *test_files: str, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    return run_pytest(
        "-p",
        "tests.conformance.recorder",
        f"--omlx-http-replay={golden_dir}",
        f"--omlx-conform={CONFORM}",
        *test_files,
        env=env,
    )


needs_conform = pytest.mark.skipif(
    not CONFORM.exists(), reason=f"{CONFORM} is not built"
)


@needs_conform
def test_replay_of_a_fresh_recording_has_no_difference(socket_dir):
    sample = socket_dir / "test_sample.py"
    sample.write_text(SAMPLE_TEST, encoding="utf-8")
    goldens = socket_dir / "goldens"
    recorded = run_pytest(
        "-p", "tests.conformance.recorder", f"--omlx-http-record={goldens}", str(sample)
    )
    assert recorded.returncode == 0, recorded.stdout
    result = replay(goldens, str(sample))
    assert result.returncode == 0, result.stdout
    assert "omlx-http-replay: 2 exchanges, 0 differences" in result.stdout

    golden = goldens / "test_sample.jsonl"
    text = golden.read_text(encoding="utf-8")
    golden.write_text(text.replace("hello", "hullo"), encoding="utf-8")
    result = replay(goldens, str(sample))
    assert result.returncode == 1, result.stdout
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert len(diffs) == 1
    assert diffs[0].endswith(
        '::test_two_calls #0 GET /text?x=1: body /word: golden "hullo" != actual "hello"'
    )
    assert "omlx-http-replay: 2 exchanges, 1 differences" in result.stdout


@needs_conform
def test_replay_leaves_no_temporary_files(socket_dir):
    tmp = socket_dir / "tmp"
    tmp.mkdir()
    result = replay(
        GOLDEN_DIR,
        "tests/test_sse_keepalive.py",
        "-k",
        "TestStreamingRoutesShareKeepaliveIdentity",
        env={**os.environ, "TMPDIR": str(tmp)},
    )
    assert result.returncode == 0, result.stdout
    assert "omlx-http-replay: 2 exchanges, 0 differences" in result.stdout
    assert sorted(path.name for path in tmp.glob("omlx-http-*")) == []


@needs_conform
def test_replay_of_the_committed_goldens_has_no_difference():
    result = replay(
        GOLDEN_DIR,
        "tests/integration/test_server_endpoints.py",
        "tests/test_sse_keepalive.py",
        "tests/test_api_auth.py",
        "tests/test_server_queue_full_handler.py",
    )
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert diffs == []
    assert "omlx-http-replay: 261 exchanges, 0 differences" in result.stdout
    assert result.returncode == 0, result.stdout


@needs_conform
def test_replay_reports_a_seeded_mutation(socket_dir):
    golden = (GOLDEN_DIR / "test_sse_keepalive.jsonl").read_text(encoding="utf-8")
    assert golden.count('\\"content\\":\\"Hi\\"') == 1
    (socket_dir / "test_sse_keepalive.jsonl").write_text(
        golden.replace('\\"content\\":\\"Hi\\"', '\\"content\\":\\"Ho\\"'),
        encoding="utf-8",
    )
    result = replay(socket_dir, "tests/test_sse_keepalive.py")
    assert result.returncode == 1, result.stdout
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert diffs == [
        "DIFF tests/test_sse_keepalive.py::TestStreamingRoutesShareKeepaliveIdentity"
        "::test_chat_completion_stream #0 POST /v1/chat/completions: stream event 2 "
        '(message): text at /choices/0/delta/content golden "Ho there" != actual "Hi there"'
    ]
    assert "omlx-http-replay: 2 exchanges, 1 differences" in result.stdout


@needs_conform
def test_replay_reports_recorded_exchanges_no_test_requested(socket_dir):
    lines = (GOLDEN_DIR / "test_sse_keepalive.jsonl").read_text(encoding="utf-8")
    first = json.loads(lines.splitlines()[0])
    extra = [
        {**first, "seq": 7},
        {**first, "test": "tests/test_sse_keepalive.py::TestGone::test_deleted"},
    ]
    (socket_dir / "test_sse_keepalive.jsonl").write_text(
        lines + "".join(json.dumps(record) + "\n" for record in extra),
        encoding="utf-8",
    )
    result = replay(socket_dir, "tests/test_sse_keepalive.py")
    assert result.returncode == 1, result.stdout
    diffs = [line for line in result.stdout.splitlines() if line.startswith("DIFF")]
    assert diffs == [
        "DIFF tests/test_sse_keepalive.py::TestGone::test_deleted: "
        "recorded test did not run",
        "DIFF tests/test_sse_keepalive.py::TestStreamingRoutesShareKeepaliveIdentity"
        "::test_chat_completion_stream#7: recorded exchange was not requested",
    ]
    assert "omlx-http-replay: 2 exchanges, 2 differences, 0 not judged" in (
        result.stdout
    )


@needs_conform
def test_replay_does_not_judge_tests_a_selection_left_out():
    selected = replay(
        GOLDEN_DIR, "tests/test_sse_keepalive.py", "-k", "test_chat_completion_stream"
    )
    assert selected.returncode == 0, selected.stdout
    assert "omlx-http-replay: 1 exchanges, 0 differences, 1 not judged" in (
        selected.stdout
    )
    one = replay(
        GOLDEN_DIR,
        "tests/test_sse_keepalive.py::TestStreamingRoutesShareKeepaliveIdentity"
        "::test_completion_stream",
    )
    assert one.returncode == 0, one.stdout
    assert "omlx-http-replay: 1 exchanges, 0 differences, 1 not judged" in one.stdout
