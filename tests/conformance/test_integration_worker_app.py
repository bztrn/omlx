# SPDX-License-Identifier: Apache-2.0
"""Worker mode serves EWP v1 under /_engine/v1 beside the public app."""

import json
import os
from types import SimpleNamespace

import httpx
import mlx.core as mx
import pytest

from omlx import cli, server
from omlx.api.openai_models import ChatCompletionRequest
from omlx.model_settings import ModelSettings

MODEL = "tiny-llama"
SETTINGS = {"temperature": 0.3, "top_k": 7, "max_tokens": 64}


@pytest.fixture
async def worker_client():
    transport = httpx.ASGITransport(app=server.create_worker_app())
    async with httpx.AsyncClient(transport=transport, base_url="http://w") as client:
        yield client


async def test_engine_paths_reach_the_ewp_router(worker_client):
    response = await worker_client.get("/_engine/v1/hello")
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


async def test_unknown_engine_paths_stay_in_the_engine_host(worker_client):
    for path in ("/_engine", "/_engine/v2/hello", "/_engine/v1/nope"):
        response = await worker_client.get(path)
        assert (response.status_code, response.json()) == (
            404,
            {"detail": "Not Found"},
        ), path


async def test_other_paths_reach_the_public_app(worker_client):
    response = await worker_client.get("/openapi.json")
    assert response.status_code == 200
    paths = response.json()["paths"]
    assert "/v1/chat/completions" in paths
    assert not [path for path in paths if path.startswith("/_engine")]


def test_the_public_app_has_no_engine_routes():
    paths = [getattr(route, "path", "") for route in server.app.routes]
    assert not [path for path in paths if path.startswith("/_engine")]


def test_ewp_sampling_fills_what_the_generation_left_out():
    assert server.ewp_sampling("tiny-llama", {}) == {
        "temperature": 1.0,
        "top_p": 0.95,
        "top_k": 0,
        "repetition_penalty": 1.0,
        "min_p": 0.0,
        "presence_penalty": 0.0,
        "frequency_penalty": 0.0,
        "max_tokens": 32768,
        "xtc_probability": 0.0,
        "xtc_threshold": 0.1,
    }


def test_ewp_sampling_keeps_what_the_generation_set():
    explicit = {
        "max_tokens": 16,
        "temperature": 0.0,
        "top_p": 0.5,
        "top_k": 7,
        "min_p": 0.1,
        "repetition_penalty": 1.2,
        "presence_penalty": 0.3,
        "frequency_penalty": 0.4,
        "stop": ["."],
        "seed": 11,
    }
    assert server.ewp_sampling("tiny-llama", explicit) == {
        **explicit,
        "xtc_probability": 0.0,
        "xtc_threshold": 0.1,
    }


def test_worker_socket_serves_the_worker_app(tmp_path):
    config, sockets = cli._bind_worker_socket(
        str(tmp_path / "pyhost.sock"), log_level="warning"
    )
    try:
        assert (config.app, config.factory) == ("omlx.server:create_worker_app", True)
    finally:
        for sock in sockets:
            sock.close()


class RecordingEngine:
    """An engine that records the keyword arguments of each chat stream."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    async def stream_chat(self, messages, tools=None, **kwargs):
        self.calls.append(kwargs)
        yield SimpleNamespace(
            new_text="ok",
            finished=True,
            finish_reason="stop",
            prompt_tokens=1,
            completion_tokens=1,
            cached_tokens=0,
            tool_calls=None,
        )


class StubPool:
    """The parts of the engine pool the EWP router and the settings lookup use."""

    def __init__(self, engine: RecordingEngine) -> None:
        self.engine = engine

    def get_entry(self, model_id):
        return None

    def resolve_model_id(self, model_id, settings_manager):
        return model_id

    async def get_engine(self, model_id, _lease=False):
        return self.engine

    async def release_engine(self, model_id):
        return None


def use_settings(monkeypatch, **fields) -> None:
    settings = ModelSettings(**fields)
    manager = SimpleNamespace(
        get_settings=lambda model_id: settings if model_id == MODEL else None
    )
    monkeypatch.setattr(server._server_state, "settings_manager", manager)
    monkeypatch.setattr(server._server_state, "sampling", server.SamplingDefaults())


async def test_the_worker_app_completes_sampling_from_the_model_settings(
    monkeypatch,
):
    engine = RecordingEngine()
    monkeypatch.setattr(server._server_state, "engine_pool", StubPool(engine))
    use_settings(monkeypatch, **SETTINGS)
    transport = httpx.ASGITransport(app=server.create_worker_app())
    async with httpx.AsyncClient(transport=transport, base_url="http://w") as client:
        response = await client.post(
            "/_engine/v1/generations",
            json={
                "id": "wired",
                "model": MODEL,
                "input": {
                    "type": "chat",
                    "messages": [{"role": "user", "content": "hi"}],
                },
            },
        )
    assert response.status_code == 200
    out = [
        frame for frame in response.text.split("\n\n") if frame.startswith("event: out")
    ]
    assert json.loads(out[0].split("data: ", 1)[1])["finished"] is True
    assert engine.calls == [
        {
            "temperature": 0.3,
            "top_p": 0.95,
            "top_k": 7,
            "repetition_penalty": 1.0,
            "min_p": 0.0,
            "presence_penalty": 0.0,
            "frequency_penalty": 0.0,
            "max_tokens": 64,
            "xtc_probability": 0.0,
            "xtc_threshold": 0.1,
        }
    ]


def route_sampling(explicit: dict) -> dict:
    """What the chat route passes to get_sampling_params for the same request."""
    request = ChatCompletionRequest(
        model=MODEL, messages=[{"role": "user", "content": "hi"}], **explicit
    )
    values = server.get_sampling_params(
        request.temperature,
        request.top_p,
        request.model,
        req_top_k=getattr(request, "top_k", None),
        req_repetition_penalty=getattr(request, "repetition_penalty", None),
        req_min_p=getattr(request, "min_p", None),
        req_presence_penalty=getattr(request, "presence_penalty", None),
        req_frequency_penalty=getattr(request, "frequency_penalty", None),
        req_max_tokens=request.max_tokens,
        req_xtc_probability=getattr(request, "xtc_probability", None),
        req_xtc_threshold=getattr(request, "xtc_threshold", None),
    )
    return dict(zip(server._SAMPLING_KEYS, values, strict=True))


@pytest.mark.parametrize("force_sampling", [False, True])
@pytest.mark.parametrize(
    "explicit",
    [
        {},
        {"temperature": 0.9},
        {"temperature": 0.9, "top_k": 3, "max_tokens": 8},
        {"top_p": 0.5, "min_p": 0.2, "repetition_penalty": 1.1},
        {"presence_penalty": 0.4, "frequency_penalty": 0.6, "max_tokens": 9},
    ],
)
def test_ewp_sampling_equals_the_chat_route_for_the_same_settings(
    monkeypatch, explicit, force_sampling
):
    monkeypatch.setattr(server._server_state, "engine_pool", None)
    use_settings(monkeypatch, **SETTINGS, force_sampling=force_sampling)
    resolved = server.ewp_sampling(MODEL, explicit)
    expected = route_sampling(explicit)
    assert list(resolved) == list(expected)
    for key in expected:
        assert (key, resolved[key]) == (key, expected[key])


class PublicStandIn:
    """Stands in for the public app and records every scope it receives."""

    def __init__(self) -> None:
        self.scopes: list[tuple[str, str | None]] = []

    async def __call__(self, scope, receive, send) -> None:
        self.scopes.append((scope["type"], scope.get("path")))
        if scope["type"] == "http":
            await send({"type": "http.response.start", "status": 200, "headers": []})
            await send({"type": "http.response.body", "body": b"public"})


@pytest.fixture
def public(monkeypatch):
    stand_in = PublicStandIn()
    monkeypatch.setattr(server, "app", stand_in)
    return stand_in


async def test_paths_that_only_start_like_the_engine_prefix_are_public(public):
    transport = httpx.ASGITransport(app=server.create_worker_app())
    async with httpx.AsyncClient(transport=transport, base_url="http://w") as client:
        for path in ("/_engineering", "/_engine-x"):
            response = await client.get(path)
            assert (response.status_code, response.text) == (200, "public"), path
    assert public.scopes == [("http", "/_engineering"), ("http", "/_engine-x")]


async def test_engine_paths_never_reach_the_public_app(public):
    transport = httpx.ASGITransport(app=server.create_worker_app())
    async with httpx.AsyncClient(transport=transport, base_url="http://w") as client:
        answers = [
            ((await client.get(path)).status_code, path)
            for path in ("/_engine", "/_engine/", "/_engine/v1/hello")
        ]
    assert answers == [
        (404, "/_engine"),
        (404, "/_engine/"),
        (200, "/_engine/v1/hello"),
    ]
    assert public.scopes == []


async def test_the_lifespan_reaches_the_public_app(public):
    async def receive():
        return {"type": "lifespan.startup"}

    async def send(message):
        raise AssertionError(message)

    await server.create_worker_app()({"type": "lifespan"}, receive, send)
    assert public.scopes == [("lifespan", None)]


async def test_an_engine_websocket_is_closed_by_the_engine_host(public):
    sent = []

    async def receive():
        return {"type": "websocket.connect"}

    async def send(message):
        sent.append(message)

    scope = {
        "type": "websocket",
        "path": "/_engine/v1/hello",
        "raw_path": b"/_engine/v1/hello",
        "root_path": "",
        "scheme": "ws",
        "query_string": b"",
        "headers": [],
        "server": ("w", 80),
        "client": ("127.0.0.1", 1),
        "subprotocols": [],
    }
    await server.create_worker_app()(scope, receive, send)
    assert sent == [{"type": "websocket.close", "code": 1000, "reason": ""}]
    assert public.scopes == []
