# SPDX-License-Identifier: Apache-2.0
"""E2 on a real worker: public exchanges recorded directly replay through the front door.

The exchanges are recorded at run time and never committed: generated text
depends on the MLX device (CPU here, Metal on a Mac).
"""

import copy
import json
import subprocess
import tempfile
from pathlib import Path

import httpx
import pytest

from tests.conformance.live import API_KEY, MODEL_ID, live_pair
from tests.conformance.native_bin import native_binary
from tests.conformance.recorder import MASKS_FILE

# Fields that differ between two runs of one server: wall-clock durations and
# the memory state of the pool. Everything else is compared.
TIMING = [
    "/usage/time_to_first_token",
    "/usage/total_time",
    "/usage/prompt_eval_duration",
    "/usage/generation_duration",
    "/usage/time_to_first_visible_token",
]
LIVE_MASKS = {
    "/health": [
        "/engine_pool/loaded_count",
        "/engine_pool/final_ceiling",
        "/engine_pool/current_model_memory",
    ],
    "/v1/chat/completions": TIMING,
    "/v1/completions": TIMING,
}

JSON = {"content-type": "application/json"}
BEARER = {"authorization": f"Bearer {API_KEY}"}
ANTHROPIC = {"x-api-key": API_KEY, "anthropic-version": "2023-06-01"}
MESSAGES = [{"role": "user", "content": "hello world"}]
CHAT = {"model": MODEL_ID, "messages": MESSAGES, "max_tokens": 8, "temperature": 0}
COMPLETION = {
    "model": MODEL_ID,
    "prompt": "hello world",
    "max_tokens": 8,
    "temperature": 0,
}
REQUESTS = [
    ("models", "GET", "/v1/models", BEARER, None),
    ("health", "GET", "/health", {}, None),
    ("chat", "POST", "/v1/chat/completions", BEARER | JSON, CHAT),
    (
        "chat_stream",
        "POST",
        "/v1/chat/completions",
        BEARER | JSON,
        CHAT | {"stream": True, "stream_options": {"include_usage": True}},
    ),
    ("completion", "POST", "/v1/completions", BEARER | JSON, COMPLETION),
    (
        "completion_stream",
        "POST",
        "/v1/completions",
        BEARER | JSON,
        COMPLETION | {"stream": True},
    ),
    ("messages", "POST", "/v1/messages", ANTHROPIC | JSON, CHAT),
    (
        "messages_stream",
        "POST",
        "/v1/messages",
        ANTHROPIC | JSON,
        CHAT | {"stream": True},
    ),
    (
        "unknown_model",
        "POST",
        "/v1/chat/completions",
        BEARER | JSON,
        CHAT | {"model": "no-such-model"},
    ),
    ("wrong_key", "GET", "/v1/models", {"authorization": "Bearer sk-wrong"}, None),
]


@pytest.fixture(scope="module")
def servers():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(Path(directory), front_door) as pair,
    ):
        yield pair


def record(base_url: str) -> list[dict]:
    """Send REQUESTS to ``base_url`` and return them as golden records."""
    records = []
    with httpx.Client(base_url=base_url, timeout=60) as client:
        for name, method, target, headers, body in REQUESTS:
            content = b"" if body is None else json.dumps(body).encode()
            request = client.build_request(
                method, target, headers=headers, content=content
            )
            response = client.send(request)
            records.append(
                {
                    "test": f"live::{name}",
                    "seq": 0,
                    "request": {
                        "method": method,
                        "target": target,
                        "headers": [
                            [k.lower(), v] for k, v in request.headers.multi_items()
                        ],
                        "body": content.decode(),
                    },
                    "response": {
                        "status": response.status_code,
                        "headers": [
                            [k.lower(), v] for k, v in response.headers.multi_items()
                        ],
                        "body": response.text,
                        "complete": True,
                    },
                }
            )
    return records


def live_masks() -> dict:
    """The committed masks plus LIVE_MASKS."""
    masks = json.loads(MASKS_FILE.read_text(encoding="utf-8"))
    rules = {rule["path"]: rule for rule in masks["rules"]}
    for path, pointers in LIVE_MASKS.items():
        rules[path]["json"] = rules[path]["json"] + pointers
    return masks


def replay(
    base_url: str, records: list[dict], directory: Path
) -> subprocess.CompletedProcess:
    goldens = directory / "live.jsonl"
    goldens.write_text("".join(json.dumps(r) + "\n" for r in records), encoding="utf-8")
    masks = directory / "masks.json"
    masks.write_text(json.dumps(live_masks()), encoding="utf-8")
    return subprocess.run(
        [
            str(native_binary("omlx-conform")),
            "replay",
            "--base-url",
            base_url,
            "--goldens",
            str(goldens),
            "--masks",
            str(masks),
        ],
        capture_output=True,
        text=True,
        timeout=300,
    )


def test_recorded_requests_cover_the_public_dialects(servers):
    direct, _ = servers
    records = record(direct.base_url)
    statuses = {r["test"]: r["response"]["status"] for r in records}
    assert statuses == {
        "live::models": 200,
        "live::health": 200,
        "live::chat": 200,
        "live::chat_stream": 200,
        "live::completion": 200,
        "live::completion_stream": 200,
        "live::messages": 200,
        "live::messages_stream": 200,
        "live::unknown_model": 404,
        "live::wrong_key": 401,
    }


def test_direct_exchanges_replay_through_the_front_door(servers, tmp_path):
    direct, door = servers
    result = replay(door.base_url, record(direct.base_url), tmp_path)
    assert result.stdout.splitlines() == ["replay: 10 exchanges, 0 with differences"]
    assert result.returncode == 0


def test_a_changed_answer_is_reported(servers, tmp_path):
    direct, door = servers
    records = record(direct.base_url)
    changed = copy.deepcopy(records)
    chat = next(r for r in changed if r["test"] == "live::chat")
    body = json.loads(chat["response"]["body"])
    body["choices"][0]["message"]["content"] = "changed"
    chat["response"]["body"] = json.dumps(body)
    result = replay(door.base_url, changed, tmp_path)
    lines = result.stdout.splitlines()
    assert lines[-1] == "replay: 10 exchanges, 1 with differences"
    assert lines[0].startswith(
        "DIFF live::chat #0 POST /v1/chat/completions: "
        'body /choices/0/message/content: golden "changed" != actual '
    )
    assert result.returncode == 1
