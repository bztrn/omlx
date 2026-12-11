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
