# SPDX-License-Identifier: Apache-2.0
"""Tests for the EWP v1 host router."""

import asyncio
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
from collections.abc import Iterator
from pathlib import Path

import httpx
import mlx.core as mx
import pytest
from fastapi import FastAPI

from omlx.engine.base import GenerationOutput
from omlx.exceptions import (
    ModelLoadingError,
    ModelNotFoundError,
    ModelTooLargeError,
    SchedulerQueueFullError,
)
from omlx.worker.ewp_host import create_ewp_router
from tests.conformance.native_bin import native_binary
from tests.conformance.recorder import serve_on_uds
from tests.conformance.tiny_host import READY as TINY_HOST_READY
from tests.conformance.tiny_model import MODEL_ID
from tests.integration.test_server_endpoints import (
    MockEmbeddingEngineImpl,
    MockRerankerEngineImpl,
)

PREFIX = "/_engine/v1"
CHAT = {"type": "chat", "messages": [{"role": "user", "content": "hello world"}]}


def out(new_text: str, completion_tokens: int, finished: bool = False, **extra):
    return GenerationOutput(
        text="",
        new_text=new_text,
        prompt_tokens=3,
        completion_tokens=completion_tokens,
        finished=finished,
        finish_reason="length" if finished else None,
        **extra,
    )


class Gate:
    """A point where the stub engine waits until the test opens it."""

    def __init__(self) -> None:
        self.reached = threading.Event()
        self._loop: asyncio.AbstractEventLoop | None = None
        self._open: asyncio.Event | None = None

    async def wait(self) -> None:
        self._loop = asyncio.get_running_loop()
        self._open = asyncio.Event()
        self.reached.set()
        await self._open.wait()

    def open(self) -> None:
        assert self.reached.wait(10)
        self._loop.call_soon_threadsafe(self._open.set)


class StubEngine:
    """A generation engine that replays a script of outputs, gates and errors."""

    def __init__(self, script: list) -> None:
        self.script = script
        self.calls: list[tuple] = []
        self.active = 0
        self.closed = threading.Event()
        self.close_error: Exception | None = None

    def active_request_count(self) -> int:
        return self.active

    async def _run(self):
        self.active += 1
        try:
            for step in self.script:
                if isinstance(step, Gate):
                    await step.wait()
                elif isinstance(step, Exception):
                    raise step
                else:
                    yield step
        finally:
            self.active -= 1
            self.closed.set()
            if self.close_error is not None:
                raise self.close_error

    def stream_chat(self, messages, tools=None, **kwargs):
        self.calls.append(("chat", messages, tools, kwargs))
        return self._run()

    def stream_generate(self, prompt, **kwargs):
        self.calls.append(("completion", prompt, kwargs))
        return self._run()

    def prepare_chat_prompt(self, messages, tools=None, chat_template_kwargs=None):
        self.calls.append(("prepare", messages, tools, chat_template_kwargs))
        return "<prompt>", [5, 6, 7]


class StubEntry:
    def __init__(self) -> None:
        self.engine = None
        self.in_use = 0


class StubPool:
    """The part of EnginePool the host uses, backed by given engines."""

    def __init__(self, engines: dict) -> None:
        self.engines = engines
        self.entries = {model_id: StubEntry() for model_id in engines}
        self.load_error: Exception | None = None
        self.load_gate: Gate | None = None
        self.released = threading.Event()
        self.unload_result: bool | Exception = True
        self.unloads: list[tuple] = []

    def get_entry(self, model_id):
        return self.entries.get(model_id)

    async def get_engine(self, model_id, _lease=False):
        entry = self.entries.get(model_id)
        if entry is None:
            raise ModelNotFoundError(model_id, sorted(self.entries))
        if self.load_error is not None:
            raise self.load_error
        if self.load_gate is not None:
            await self.load_gate.wait()
        entry.engine = self.engines[model_id]
        entry.in_use += int(_lease)
        return entry.engine

    async def release_engine(self, model_id) -> None:
        self.entries[model_id].in_use -= 1
        self.released.set()

    def get_status(self):
        return {
            "current_model_memory": sum(
                700 for entry in self.entries.values() if entry.engine is not None
            ),
            "models": [
                {
                    "id": model_id,
                    "loaded": entry.engine is not None,
                    "is_loading": False,
                    "estimated_size": 1000,
                    "resident_estimated_size": 900,
                    "actual_size": 700 if entry.engine is not None else None,
                    "pinned": model_id == "llm",
                }
                for model_id, entry in self.entries.items()
            ],
        }

    async def request_unload(self, model_id, *, reason, abort_active):
        self.unloads.append((model_id, reason, abort_active))
        if isinstance(self.unload_result, Exception):
            raise self.unload_result
        if self.unload_result:
            self.entries[model_id].engine = None
        return self.unload_result


@pytest.fixture
def socket_dir() -> Iterator[Path]:
    # AF_UNIX paths are limited to about 100 bytes; pytest's tmp_path can exceed that.
    with tempfile.TemporaryDirectory(prefix="ewp", dir="/tmp") as directory:
        yield Path(directory)


class Host:
    def __init__(self, pool, client: httpx.Client, socket: Path) -> None:
        self.pool = pool
        self.client = client
        self.socket = socket

    def generate(self, body: dict) -> httpx.Response:
        return self.client.post(f"{PREFIX}/generations", json=body)

    def events(self, body: dict) -> list[tuple[str, dict]]:
        response = self.generate(body)
        assert response.status_code == 200, response.text
        return parse_events(response.text)


def parse_events(text: str) -> list[tuple[str, dict]]:
    events = []
    for frame in text.split("\n\n"):
        if frame.startswith("event: "):
            name, data = frame.split("\n", 1)
            events.append((name[len("event: ") :], json.loads(data[len("data: ") :])))
    return events


@pytest.fixture
def host_for(socket_dir):
    stack = []

    def start(pool, keepalive_seconds: float = 10.0, resolve_sampling=None) -> Host:
        app = FastAPI()
        app.include_router(
            create_ewp_router(
                lambda: pool, keepalive_seconds, resolve_sampling=resolve_sampling
            )
        )
        socket = socket_dir / f"h{len(stack)}.sock"
        serving = serve_on_uds(app, socket)
        serving.__enter__()
        client = httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)),
            base_url="http://ewp",
            timeout=30,
        )
        stack.append((client, serving))
        return Host(pool, client, socket)

    yield start
    for client, serving in reversed(stack):
        client.close()
        serving.__exit__(None, None, None)


def request(generation_id: str, model: str = "llm", **sampling) -> dict:
    return {"id": generation_id, "model": model, "input": CHAT, "sampling": sampling}


def test_hello(host_for):
    host = host_for(StubPool({}))
    response = host.client.get(f"{PREFIX}/hello")
    assert response.status_code == 200
    assert response.json() == {
        "ewp": 1,
        "host": "python",
        "pid": os.getpid(),
        "mlx": mx.__version__,
        "families": ["*"],
        "capabilities": [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank",
        ],
    }


def test_generation_stream_is_exact(host_for):
    engine = StubEngine(
        [
            out("Hel", 1),
            out("lo", 2, finished=True, cached_tokens=2, tool_calls=[{"name": "f"}]),
        ]
    )
    host = host_for(StubPool({"llm": engine}))
    body = request("g1", max_tokens=5, temperature=0)
    body["input"] = {
        **CHAT,
        "tools": [{"type": "function"}],
        "chat_template_kwargs": {"k": 1},
    }
    response = host.generate(body)
    assert response.status_code == 200
    assert response.headers["content-type"] == "text/event-stream; charset=utf-8"
    assert response.headers["cache-control"] == "no-cache"
    assert response.text == (
        'event: queued\ndata: {"id":"g1","model":"llm"}\n\n'
        'event: loading\ndata: {"model":"llm"}\n\n'
        'event: out\ndata: {"new_text":"Hel","finished":false,"finish_reason":null,'
        '"prompt_tokens":3,"completion_tokens":1,"cached_tokens":0,"tool_calls":null}\n\n'
        'event: out\ndata: {"new_text":"lo","finished":true,"finish_reason":"length",'
        '"prompt_tokens":3,"completion_tokens":2,"cached_tokens":2,'
        '"tool_calls":[{"name":"f"}]}\n\n'
    )
    assert engine.calls == [
        (
            "chat",
            CHAT["messages"],
            [{"type": "function"}],
            {
                "max_tokens": 5,
                "temperature": 0.0,
                "chat_template_kwargs": {"k": 1},
            },
        )
    ]
    assert host.pool.entries["llm"].in_use == 0

    names = [name for name, _ in host.events(request("g2"))]
    assert names == ["queued", "out", "out"]
    assert engine.calls[1][3] == {}


def test_resolver_supplies_the_sampling_the_request_left_out(host_for):
    engine = StubEngine([out("x", 1, finished=True)])
    resolved = []

    def resolve(model_id, explicit):
        resolved.append((model_id, explicit))
        return {"max_tokens": 4096, "temperature": 0.2, "top_p": 0.95, **explicit}

    host = host_for(StubPool({"llm": engine}), resolve_sampling=resolve)
    host.events(request("g1"))
    host.events(request("g2", temperature=0, stop=["."]))
    assert resolved == [("llm", {}), ("llm", {"temperature": 0.0, "stop": ["."]})]
    assert [call[3] for call in engine.calls] == [
        {"max_tokens": 4096, "temperature": 0.2, "top_p": 0.95},
        {"max_tokens": 4096, "temperature": 0.0, "top_p": 0.95, "stop": ["."]},
    ]


def test_completion_input_and_unknown_fields(host_for):
    engine = StubEngine([out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}))
    body = {
        "id": "g1",
        "model": "llm",
        "input": {"type": "completion", "prompt": "once", "later": True},
        "sampling": {"stop": ["."], "seed": 7, "later": 1},
        "later": {"a": 1},
    }
    events = host.events(body)
    assert [name for name, _ in events] == ["queued", "loading", "out"]
    assert engine.calls == [("completion", "once", {"stop": ["."], "seed": 7})]


@pytest.mark.parametrize(
    ("body", "message"),
    [
        (b"{not json", ": Invalid JSON: key must be a string at line 1 column 2"),
        (
            json.dumps(request("has space")).encode(),
            "id: String should match pattern '^[A-Za-z0-9._:-]{1,128}$'",
        ),
        (
            json.dumps(
                {**request("g"), "input": {"type": "chat", "messages": []}}
            ).encode(),
            "input.chat.messages: List should have at least 1 item after validation, not 0",
        ),
        (
            json.dumps(request("g", max_tokens=0)).encode(),
            "sampling.max_tokens: Input should be greater than or equal to 1",
        ),
        (
            json.dumps({**request("g"), "input": {"type": "image"}}).encode(),
            "input: Input tag 'image' found using 'type' does not match any of the "
            "expected tags: 'chat', 'completion'",
        ),
    ],
)
def test_invalid_generation_requests(host_for, body, message):
    host = host_for(StubPool({"llm": StubEngine([])}))
    response = host.client.post(f"{PREFIX}/generations", content=body)
    assert response.status_code == 400
    assert response.json() == {"error": {"code": "invalid_request", "message": message}}
    assert host.pool.entries["llm"].in_use == 0


def test_duplicate_id_is_refused_while_live(host_for):
    gate = Gate()
    engine = StubEngine([gate, out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}))
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        assert gate.reached.wait(10)
        duplicate = host.generate(request("g1"))
        assert duplicate.status_code == 409
        assert duplicate.json() == {
            "error": {
                "code": "duplicate_generation",
                "message": "generation 'g1' is still running",
            }
        }
        gate.open()
        live.read()
    assert [name for name, _ in parse_events(live.text)] == ["queued", "loading", "out"]
    engine.script = [out("y", 1, finished=True)]
    assert [name for name, _ in host.events(request("g1"))] == ["queued", "out"]


@pytest.mark.parametrize(
    ("failure", "code", "message"),
    [
        (
            SchedulerQueueFullError(32, 32),
            "queue_full",
            "Scheduler waiting queue full: 32 >= 32",
        ),
        (RuntimeError("boom"), "internal", "boom"),
    ],
)
def test_engine_failure_becomes_an_error_event(host_for, failure, code, message):
    engine = StubEngine([out("a", 1), failure])
    host = host_for(StubPool({"llm": engine}))
    events = host.events(request("g1"))
    assert [name for name, _ in events] == ["queued", "loading", "out", "error"]
    assert events[-1][1] == {"code": code, "message": message}
    assert host.pool.entries["llm"].in_use == 0


def test_load_failure_and_unknown_model_become_error_events(host_for):
    pool = StubPool({"llm": StubEngine([])})
    host = host_for(pool)
    events = host.events(request("g1", model="nope"))
    assert events == [
        ("queued", {"id": "g1", "model": "nope"}),
        (
            "error",
            {
                "code": "model_not_found",
                "message": "Model 'nope' not found. Available models: llm",
            },
        ),
    ]
    pool.load_error = ModelTooLargeError("llm", 2048, 1024)
    events = host.events(request("g2"))
    assert events[-1][0] == "error"
    assert events[-1][1]["code"] == "insufficient_memory"
    assert events[-1][1]["message"] == str(pool.load_error)
    assert pool.entries["llm"].in_use == 0


def test_stream_that_ends_early_is_an_internal_error(host_for):
    host = host_for(StubPool({"llm": StubEngine([out("a", 1)])}))
    events = host.events(request("g1"))
    assert events[-1] == (
        "error",
        {"code": "internal", "message": "engine stream ended early"},
    )


def test_non_generation_model_is_refused_in_the_stream(host_for):
    host = host_for(StubPool({"embed": MockEmbeddingEngineImpl("embed")}))
    events = host.events(request("g1", model="embed"))
    assert events[-1] == (
        "error",
        {
            "code": "invalid_request",
            "message": "Model 'embed' is not a generation model",
        },
    )
    assert host.pool.entries["embed"].in_use == 0


def test_keepalive_comment_while_the_engine_is_silent(host_for):
    gate = Gate()
    engine = StubEngine([gate, out("x", 1, finished=True)])
    host = host_for(StubPool({"llm": engine}), keepalive_seconds=0.01)
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        received = ""
        for chunk in live.iter_text():
            received += chunk
            if ": ka\n\n" in received:
                gate.open()
    frames = received.split("\n\n")
    assert frames[0].startswith("event: queued")
    assert frames[1].startswith("event: loading")
    assert frames[2] == ": ka"
    assert frames[-2].startswith("event: out")
    assert set(frames[2:-2]) == {": ka"}


def test_keepalive_and_delete_while_the_model_loads(host_for):
    engine = StubEngine([out("x", 1, finished=True)])
    pool = StubPool({"llm": engine})
    pool.load_gate = Gate()
    host = host_for(pool, keepalive_seconds=0.01)
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        received = ""
        for chunk in live.iter_text():
            if not received.endswith(": ka\n\n") and (received + chunk).endswith(
                ": ka\n\n"
            ):
                deleted = host.client.delete(f"{PREFIX}/generations/g1")
                assert deleted.status_code == 204
            received += chunk
    frames = received.split("\n\n")
    assert frames[:3] == [
        'event: queued\ndata: {"id":"g1","model":"llm"}',
        'event: loading\ndata: {"model":"llm"}',
        ": ka",
    ]
    assert set(frames[2:-2]) == {": ka"}
    assert frames[-2:] == [
        'event: out\ndata: {"new_text":"","finished":true,"finish_reason":"abort",'
        '"prompt_tokens":0,"completion_tokens":0,"cached_tokens":0,"tool_calls":null}',
        "",
    ]
    assert pool.entries["llm"].in_use == 0
    pool.load_gate.open()
    assert pool.released.wait(10)
    assert (pool.entries["llm"].in_use, engine.calls) == (0, [])


def test_delete_ends_a_blocked_generation_with_abort(host_for):
    gate = Gate()
    engine = StubEngine([out("a", 4, cached_tokens=1), gate])
    host = host_for(StubPool({"llm": engine}))
    assert host.client.delete(f"{PREFIX}/generations/never-started").status_code == 204
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        assert gate.reached.wait(10)
        for _ in range(2):
            deleted = host.client.delete(f"{PREFIX}/generations/g1")
            assert (deleted.status_code, deleted.content) == (204, b"")
        live.read()
    events = parse_events(live.text)
    assert [name for name, _ in events] == ["queued", "loading", "out", "out"]
    assert events[-1][1] == {
        "new_text": "",
        "finished": True,
        "finish_reason": "abort",
        "prompt_tokens": 3,
        "completion_tokens": 4,
        "cached_tokens": 1,
        "tool_calls": None,
    }
    assert engine.closed.wait(10)
    assert (engine.active, host.pool.entries["llm"].in_use) == (0, 0)


def test_lease_is_released_when_closing_the_stream_fails(host_for):
    engine = StubEngine([out("x", 1, finished=True)])
    engine.close_error = RuntimeError("abort failed")
    pool = StubPool({"llm": engine})
    host = host_for(pool)
    with host.client.stream(
        "POST", f"{PREFIX}/generations", json=request("g1")
    ) as live:
        received = ""
        for chunk in live.iter_text():
            received += chunk
            if '"finished":true' in received:
                break
    assert [name for name, _ in parse_events(received)] == ["queued", "loading", "out"]
    assert pool.released.wait(10)
    assert pool.entries["llm"].in_use == 0


def test_dropped_connection_aborts_the_generation(host_for):
    gate = Gate()
    engine = StubEngine([out("a", 1), gate])
    host = host_for(StubPool({"llm": engine}))
    with host.client.stream("POST", f"{PREFIX}/generations", json=request("g1")):
        assert gate.reached.wait(10)
        assert host.pool.entries["llm"].in_use == 1
    assert engine.closed.wait(10)
    memory = host.client.get(f"{PREFIX}/memory").json()
    assert (memory["models"][0]["leases"], memory["models"][0]["active"]) == (0, 0)
    engine.script = [out("b", 1, finished=True)]
    assert [name for name, _ in host.events(request("g1"))] == ["queued", "out"]


async def test_disconnect_before_the_first_byte_frees_the_id():
    pool = StubPool({"llm": StubEngine([out("a", 1, finished=True)])})
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: pool))
    body = json.dumps(request("g1")).encode()

    async def call(messages: list[dict]) -> list[dict]:
        sent = []

        async def receive() -> dict:
            return messages.pop(0) if messages else {"type": "http.disconnect"}

        async def send(message: dict) -> None:
            sent.append(message)

        scope = {
            "type": "http",
            "asgi": {"version": "3.0", "spec_version": "2.3"},
            "http_version": "1.1",
            "method": "POST",
            "scheme": "http",
            "path": f"{PREFIX}/generations",
            "raw_path": f"{PREFIX}/generations".encode(),
            "query_string": b"",
            "root_path": "",
            "headers": [(b"content-type", b"application/json")],
            "client": ("testclient", 50000),
            "server": ("testserver", 80),
        }
        await app(scope, receive, send)
        return sent

    await call([{"type": "http.request", "body": body, "more_body": False}])
    assert pool.entries["llm"].in_use == 0
    again = await call(
        [
            {"type": "http.request", "body": body, "more_body": False},
            {"type": "http.request", "body": b"", "more_body": False},
        ]
    )
    assert again[0]["status"] == 200


def test_prepare(host_for):
    engine = StubEngine([])
    pool = StubPool({"llm": engine, "embed": MockEmbeddingEngineImpl("embed")})
    host = host_for(pool)
    body = {"model": "llm", "input": {**CHAT, "chat_template_kwargs": {"k": 1}}}
    response = host.client.post(f"{PREFIX}/prepare", json=body)
    assert response.status_code == 200
    assert response.json() == {
        "prompt": "<prompt>",
        "prompt_tokens": 3,
        "token_ids": [5, 6, 7],
    }
    assert engine.calls == [("prepare", CHAT["messages"], None, {"k": 1})]
    assert pool.entries["llm"].in_use == 0

    unsupported = host.client.post(f"{PREFIX}/prepare", json={**body, "model": "embed"})
    assert unsupported.status_code == 501
    assert unsupported.json()["error"]["code"] == "unsupported"
    assert pool.entries["embed"].in_use == 0

    missing = host.client.post(f"{PREFIX}/prepare", json={**body, "model": "nope"})
    assert (missing.status_code, missing.json()["error"]["code"]) == (
        404,
        "model_not_found",
    )

    completion = {"model": "llm", "input": {"type": "completion", "prompt": "x"}}
    refused = host.client.post(f"{PREFIX}/prepare", json=completion)
    assert (refused.status_code, refused.json()["error"]["code"]) == (
        400,
        "invalid_request",
    )


def test_memory(host_for):
    engine = StubEngine([])
    pool = StubPool({"llm": engine, "other": StubEngine([])})
    pool.entries["llm"].engine = engine
    pool.entries["llm"].in_use = 2
    engine.active = 1
    host = host_for(pool)
    response = host.client.get(f"{PREFIX}/memory")
    assert response.status_code == 200
    assert response.json() == {
        "resident_bytes": 700,
        "reserved_bytes": 0,
        "models": [
            {
                "id": "llm",
                "loaded": True,
                "loading": False,
                "pinned": True,
                "estimated_bytes": 1000,
                "resident_bytes": 700,
                "leases": 2,
                "active": 1,
            },
            {
                "id": "other",
                "loaded": False,
                "loading": False,
                "pinned": False,
                "estimated_bytes": 1000,
                "resident_bytes": 0,
                "leases": 0,
                "active": 0,
            },
        ],
    }


def test_evict(host_for):
    pool = StubPool({"llm": StubEngine([])})
    host = host_for(pool)
    response = host.client.post(f"{PREFIX}/models/llm/evict")
    assert (response.status_code, response.json()) == (
        200,
        {"id": "llm", "evicted": True},
    )
    pool.unload_result = False
    response = host.client.post(
        f"{PREFIX}/models/llm/evict", json={"abort_active": True}
    )
    assert (response.status_code, response.json()) == (
        200,
        {"id": "llm", "evicted": False},
    )
    assert pool.unloads == [("llm", "ewp evict", False), ("llm", "ewp evict", True)]

    pool.unload_result = ModelLoadingError("llm")
    response = host.client.post(f"{PREFIX}/models/llm/evict")
    assert response.status_code == 409
    assert response.json() == {
        "error": {
            "code": "model_unavailable",
            "message": "Model 'llm' is already being loaded",
        }
    }
    missing = host.client.post(f"{PREFIX}/models/nope/evict")
    assert missing.status_code == 404
    assert missing.json() == {
        "error": {"code": "model_not_found", "message": "Model 'nope' not found"}
    }


def test_embeddings_and_rerank(host_for):
    pool = StubPool(
        {
            "embed": MockEmbeddingEngineImpl("embed"),
            "rank": MockRerankerEngineImpl("rank"),
        }
    )
    host = host_for(pool)
    embedded = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "embed", "input": ["a", "b"]}
    )
    assert embedded.status_code == 200
    assert embedded.json() == {
        "embeddings": [[0.1, 0.2, 0.3], [0.1, 0.2, 0.3]],
        "total_tokens": 10,
        "dimensions": 3,
    }
    ranked = host.client.post(
        f"{PREFIX}/rerank",
        json={"model": "rank", "query": "q", "documents": ["a", "b", "c"], "top_n": 2},
    )
    assert ranked.status_code == 200
    assert ranked.json() == {
        "scores": [0.9, 0.7, 0.5],
        "indices": [0, 1],
        "total_tokens": 60,
    }
    wrong = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "rank", "input": ["a"]}
    )
    assert wrong.status_code == 400
    assert wrong.json() == {
        "error": {
            "code": "invalid_request",
            "message": "Model 'rank' is not an embedding model",
        }
    }
    wrong = host.client.post(
        f"{PREFIX}/rerank", json={"model": "embed", "query": "q", "documents": ["a"]}
    )
    assert wrong.json()["error"]["message"] == "Model 'embed' is not a reranker model"
    empty = host.client.post(
        f"{PREFIX}/embeddings", json={"model": "embed", "input": []}
    )
    assert (empty.status_code, empty.json()["error"]["code"]) == (
        400,
        "invalid_request",
    )
    assert {entry.in_use for entry in pool.entries.values()} == {0}


def test_config_apply_is_reserved_and_routes_stay_out_of_openapi(host_for):
    host = host_for(StubPool({}))
    response = host.client.post(f"{PREFIX}/config/apply", json={})
    assert response.status_code == 501
    assert response.json() == {
        "error": {
            "code": "unsupported",
            "message": "config/apply is not implemented by this host",
        }
    }
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: host.pool))
    assert app.openapi()["paths"] == {}


def _line_within(stream, seconds: float) -> str:
    """One line from the stream, or an empty string when none arrives in time."""
    lines: queue.Queue[str] = queue.Queue()
    threading.Thread(target=lambda: lines.put(stream.readline()), daemon=True).start()
    try:
        return lines.get(timeout=seconds)
    except queue.Empty:
        return ""


@pytest.fixture
def tiny_host(socket_dir):
    """The real pool with the tiny model, serving EWP and the public API on one socket.

    The pool runs in a child process: loading a real engine installs
    process-wide patches that would change later tests of this process.
    """
    socket = socket_dir / "tiny.sock"
    process = subprocess.Popen(
        [sys.executable, "-m", "tests.conformance.tiny_host", socket_dir, socket],
        cwd=Path(__file__).resolve().parent.parent,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        assert _line_within(process.stdout, 120) == f"{TINY_HOST_READY}\n"
        with httpx.Client(
            transport=httpx.HTTPTransport(uds=str(socket)),
            base_url="http://testserver",
            timeout=60,
        ) as client:
            yield Host(None, client, socket)
            assert client.post("/_test/shutdown").status_code == 200
        process.stdin.close()
        assert process.wait(timeout=60) == 0
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        process.stdout.close()


def test_ewp_text_equals_the_public_chat_stream(tiny_host):
    events = tiny_host.events(
        request("g1", model=MODEL_ID, max_tokens=16, temperature=0)
    )
    assert [name for name, _ in events[:2]] == ["queued", "loading"]
    outs = [data for name, data in events if name == "out"]
    assert len(outs) == len(events) - 2
    ewp_text = "".join(data["new_text"] for data in outs)
    assert outs[-1]["finished"] is True
    assert (outs[-1]["prompt_tokens"], outs[-1]["completion_tokens"]) == (6, 16)

    response = tiny_host.client.post(
        "/v1/chat/completions",
        json={
            "model": MODEL_ID,
            "messages": CHAT["messages"],
            "max_tokens": 16,
            "temperature": 0,
            "stream": True,
            "stream_options": {"include_usage": True},
        },
    )
    assert response.status_code == 200
    chunks = [
        json.loads(line[len("data: ") :])
        for line in response.text.splitlines()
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
    assert len(ewp_text.split()) == 16
    assert finish == [outs[-1]["finish_reason"]]
    assert (usage["prompt_tokens"], usage["completion_tokens"]) == (6, 16)

    prepared = tiny_host.client.post(
        f"{PREFIX}/prepare", json={"model": MODEL_ID, "input": CHAT}
    ).json()
    assert prepared == {
        "prompt": "<|bos|><|user|> hello world <|end|> <|assistant|>",
        "prompt_tokens": 6,
        "token_ids": [1, 5, 44, 45, 7, 6],
    }


def test_conformance_suite_passes_on_the_python_host(tiny_host):
    conform = native_binary("omlx-conform")
    result = subprocess.run(
        [str(conform), "ewp", "--uds", str(tiny_host.socket), "--model", MODEL_ID],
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
