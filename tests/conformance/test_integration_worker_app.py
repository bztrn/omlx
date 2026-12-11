# SPDX-License-Identifier: Apache-2.0
"""Worker mode serves EWP v1 under /_engine/v1 beside the public app."""

import os

import httpx
import mlx.core as mx
import pytest

from omlx import cli, server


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
