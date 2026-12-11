# SPDX-License-Identifier: Apache-2.0
"""Engine Worker Protocol v1 host: an ASGI router around the engine pool."""

import asyncio
import json
import os
from collections.abc import AsyncIterator, Callable
from typing import Annotated, Any, Literal

import anyio
import mlx.core as mx
from fastapi import APIRouter, Request
from fastapi.responses import JSONResponse, Response, StreamingResponse
from pydantic import BaseModel, Field, ValidationError
from starlette.types import Receive, Scope, Send

from ..engine.base import BaseNonStreamingEngine
from ..engine.embedding import EmbeddingEngine
from ..engine.reranker import RerankerEngine
from ..engine_pool import EnginePool
from ..exceptions import (
    InsufficientMemoryError,
    InvalidRequestError,
    ModelBusyError,
    ModelLoadingError,
    ModelNotFoundError,
    ModelTooLargeError,
    ModelUnavailableError,
    PrefillMemoryExceededError,
    RequestAbortedError,
    SchedulerQueueFullError,
)

EWP_VERSION = 1
EWP_PREFIX = "/_engine/v1"
CAPABILITIES = ["generations", "prepare", "memory", "evict", "embeddings", "rerank"]

_ERROR_CODES: tuple[tuple[type[Exception], str, int], ...] = (
    (ModelNotFoundError, "model_not_found", 404),
    (ModelTooLargeError, "insufficient_memory", 507),
    (InsufficientMemoryError, "insufficient_memory", 507),
    (ModelUnavailableError, "model_unavailable", 409),
    (ModelLoadingError, "model_unavailable", 409),
    (ModelBusyError, "model_unavailable", 409),
    (PrefillMemoryExceededError, "prefill_memory_exceeded", 400),
    (SchedulerQueueFullError, "queue_full", 503),
    (RequestAbortedError, "aborted", 409),
    (InvalidRequestError, "invalid_request", 400),
)

_ID = Annotated[str, Field(pattern=r"^[A-Za-z0-9._:-]{1,128}$")]


class _ChatInput(BaseModel):
    type: Literal["chat"]
    messages: list[dict[str, Any]] = Field(min_length=1)
    tools: list[dict[str, Any]] | None = None
    chat_template_kwargs: dict[str, Any] | None = None


class _CompletionInput(BaseModel):
    type: Literal["completion"]
    prompt: str


class _Sampling(BaseModel):
    max_tokens: int | None = Field(default=None, ge=1)
    temperature: float | None = Field(default=None, ge=0)
    top_p: float | None = None
    top_k: int | None = None
    min_p: float | None = None
    repetition_penalty: float | None = None
    presence_penalty: float | None = None
    frequency_penalty: float | None = None
    stop: list[str] | None = None
    seed: int | None = None


class _GenerationRequest(BaseModel):
    id: _ID
    model: str = Field(min_length=1)
    input: Annotated[_ChatInput | _CompletionInput, Field(discriminator="type")]
    sampling: _Sampling = _Sampling()


class _PrepareRequest(BaseModel):
    model: str = Field(min_length=1)
    input: _ChatInput


class _EvictRequest(BaseModel):
    abort_active: bool = False


class _EmbeddingsRequest(BaseModel):
    model: str = Field(min_length=1)
    input: list[str] = Field(min_length=1)


class _RerankRequest(BaseModel):
    model: str = Field(min_length=1)
    query: str
    documents: list[str] = Field(min_length=1)
    top_n: int | None = Field(default=None, ge=1)


def _error(code: str, message: str, status: int) -> JSONResponse:
    return JSONResponse({"error": {"code": code, "message": message}}, status)


def _classify(exc: Exception) -> tuple[str, int]:
    for kind, code, status in _ERROR_CODES:
        if isinstance(exc, kind):
            return code, status
    return "internal", 500


def _exception_response(exc: Exception) -> JSONResponse:
    code, status = _classify(exc)
    return _error(code, str(exc), status)


async def _parse(request: Request, model: type[BaseModel]) -> BaseModel | JSONResponse:
    try:
        return model.model_validate_json(await request.body() or b"{}")
    except ValidationError as exc:
        first = exc.errors()[0]
        where = ".".join(str(part) for part in first["loc"])
        return _error("invalid_request", f"{where}: {first['msg']}", 400)


def _sse(event: str, data: dict[str, Any]) -> bytes:
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":"))
    return f"event: {event}\ndata: {payload}\n\n".encode()


async def _next_output(stream: AsyncIterator[Any]) -> Any:
    try:
        return await stream.__anext__()
    except StopAsyncIteration:
        return None


async def _keepalive_until(
    task: asyncio.Future[Any], abort_wait: asyncio.Future[Any], seconds: float
) -> AsyncIterator[bytes]:
    while True:
        done, _ = await asyncio.wait(
            {task, abort_wait}, timeout=seconds, return_when=asyncio.FIRST_COMPLETED
        )
        if done:
            return
        yield b": ka\n\n"


class _GenerationResponse(StreamingResponse):
    """An event stream that reports its end, even when it never started."""

    def __init__(self, content: AsyncIterator[bytes], on_close: Callable[[], object]):
        super().__init__(
            content,
            media_type="text/event-stream",
            headers={"cache-control": "no-cache"},
        )
        self._on_close = on_close

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        try:
            await super().__call__(scope, receive, send)
        finally:
            self._on_close()


def create_ewp_router(
    get_pool: Callable[[], EnginePool],
    keepalive_seconds: float = 10.0,
    resolve_sampling: Callable[[str, dict[str, Any]], dict[str, Any]] | None = None,
) -> APIRouter:
    """Return the EWP v1 routes served by the pool that ``get_pool`` returns.

    ``resolve_sampling`` takes a model id and the sampling fields a generation
    set and returns the complete sampling keyword arguments for the engine.
    Without it the engine receives only the fields the generation set.
    """
    router = APIRouter(prefix=EWP_PREFIX, include_in_schema=False)
    aborts: dict[str, asyncio.Event] = {}
    late_releases: set[asyncio.Task[None]] = set()

    @router.get("/hello")
    async def hello() -> dict[str, Any]:
        return {
            "ewp": EWP_VERSION,
            "host": "python",
            "pid": os.getpid(),
            "mlx": mx.__version__,
            "families": ["*"],
            "capabilities": CAPABILITIES,
        }

    async def events(
        body: _GenerationRequest, abort: asyncio.Event
    ) -> AsyncIterator[bytes]:
        pool = get_pool()
        stream: AsyncIterator[Any] | None = None
        load: asyncio.Task[Any] | None = None
        pending: asyncio.Task[Any] | None = None
        abort_wait = asyncio.ensure_future(abort.wait())
        leased = False
        usage = {"prompt_tokens": 0, "completion_tokens": 0, "cached_tokens": 0}

        def aborted() -> bytes:
            return _sse(
                "out",
                {
                    "new_text": "",
                    "finished": True,
                    "finish_reason": "abort",
                    **usage,
                    "tool_calls": None,
                },
            )

        def release_late(task: asyncio.Task[Any]) -> None:
            if task.cancelled() or task.exception() is not None:
                return
            release = asyncio.ensure_future(pool.release_engine(body.model))
            late_releases.add(release)
            release.add_done_callback(late_releases.discard)

        try:
            yield _sse("queued", {"id": body.id, "model": body.model})
            entry = pool.get_entry(body.model)
            if entry is not None and entry.engine is None:
                yield _sse("loading", {"model": body.model})
            load = asyncio.ensure_future(pool.get_engine(body.model, _lease=True))
            async for comment in _keepalive_until(load, abort_wait, keepalive_seconds):
                yield comment
            if not load.done():
                yield aborted()
                return
            engine = load.result()
            leased = True
            if isinstance(engine, BaseNonStreamingEngine):
                yield _sse(
                    "error",
                    {
                        "code": "invalid_request",
                        "message": f"Model '{body.model}' is not a generation model",
                    },
                )
                return
            # The engine picks its own request id: a client may reuse an EWP id
            # while the engine still tears down the aborted run that carried it.
            kwargs = body.sampling.model_dump(exclude_none=True)
            if resolve_sampling is not None:
                kwargs = resolve_sampling(body.model, kwargs)
            if isinstance(body.input, _ChatInput):
                if body.input.chat_template_kwargs is not None:
                    kwargs["chat_template_kwargs"] = body.input.chat_template_kwargs
                stream = engine.stream_chat(
                    body.input.messages, tools=body.input.tools, **kwargs
                )
            else:
                stream = engine.stream_generate(body.input.prompt, **kwargs)
            while True:
                pending = asyncio.ensure_future(_next_output(stream))
                async for comment in _keepalive_until(
                    pending, abort_wait, keepalive_seconds
                ):
                    yield comment
                if not pending.done():
                    yield aborted()
                    return
                output = pending.result()
                pending = None
                if output is None:
                    yield _sse(
                        "error",
                        {"code": "internal", "message": "engine stream ended early"},
                    )
                    return
                usage = {
                    "prompt_tokens": output.prompt_tokens,
                    "completion_tokens": output.completion_tokens,
                    "cached_tokens": output.cached_tokens,
                }
                yield _sse(
                    "out",
                    {
                        "new_text": output.new_text,
                        "finished": output.finished,
                        "finish_reason": output.finish_reason
                        if output.finished
                        else None,
                        **usage,
                        "tool_calls": output.tool_calls,
                    },
                )
                if output.finished:
                    return
        except Exception as exc:
            code, _ = _classify(exc)
            yield _sse("error", {"code": code, "message": str(exc)})
        finally:
            # Starlette's cancelled response scope would cancel this cleanup again.
            with anyio.CancelScope(shield=True):
                abort_wait.cancel()
                if load is not None and not leased:
                    load.add_done_callback(release_late)
                if pending is not None and not pending.done():
                    pending.cancel()
                    await asyncio.wait({pending})
                try:
                    if stream is not None:
                        await stream.aclose()
                finally:
                    if leased:
                        await pool.release_engine(body.model)

    @router.post("/generations")
    async def generations(request: Request) -> Response:
        body = await _parse(request, _GenerationRequest)
        if isinstance(body, JSONResponse):
            return body
        if body.id in aborts:
            return _error(
                "duplicate_generation", f"generation '{body.id}' is still running", 409
            )
        abort = asyncio.Event()
        aborts[body.id] = abort
        return _GenerationResponse(
            events(body, abort), lambda: aborts.pop(body.id, None)
        )

    @router.delete("/generations/{generation_id}")
    async def delete_generation(generation_id: str) -> Response:
        abort = aborts.get(generation_id)
        if abort is not None:
            abort.set()
        return Response(status_code=204)

    @router.post("/prepare")
    async def prepare(request: Request) -> Response:
        body = await _parse(request, _PrepareRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            prepare_chat_prompt = getattr(engine, "prepare_chat_prompt", None)
            if prepare_chat_prompt is None:
                return _error(
                    "unsupported", f"model '{body.model}' cannot prepare prompts", 501
                )
            prompt, token_ids = prepare_chat_prompt(
                body.input.messages,
                body.input.tools,
                chat_template_kwargs=body.input.chat_template_kwargs,
            )
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "prompt": prompt,
                "prompt_tokens": len(token_ids),
                "token_ids": [int(token) for token in token_ids],
            }
        )

    @router.get("/memory")
    async def memory() -> dict[str, Any]:
        pool = get_pool()
        status = pool.get_status()
        rows = []
        reserved = 0
        for row in status["models"]:
            entry = pool.get_entry(row["id"])
            loaded = row["loaded"]
            if row["is_loading"]:
                reserved += row["resident_estimated_size"]
            rows.append(
                {
                    "id": row["id"],
                    "loaded": loaded,
                    "loading": row["is_loading"],
                    "pinned": row["pinned"],
                    "estimated_bytes": row["estimated_size"],
                    "resident_bytes": (
                        row["actual_size"] or row["resident_estimated_size"]
                        if loaded
                        else 0
                    ),
                    "leases": entry.in_use,
                    "active": entry.engine.active_request_count() if loaded else 0,
                }
            )
        return {
            "resident_bytes": status["current_model_memory"],
            "reserved_bytes": reserved,
            "models": rows,
        }

    @router.post("/models/{model_id}/evict")
    async def evict(model_id: str, request: Request) -> Response:
        body = await _parse(request, _EvictRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        if pool.get_entry(model_id) is None:
            return _error("model_not_found", f"Model '{model_id}' not found", 404)
        try:
            evicted = await pool.request_unload(
                model_id, reason="ewp evict", abort_active=body.abort_active
            )
        except Exception as exc:
            return _exception_response(exc)
        return JSONResponse({"id": model_id, "evicted": evicted})

    @router.post("/embeddings")
    async def embeddings(request: Request) -> Response:
        body = await _parse(request, _EmbeddingsRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            if not isinstance(engine, EmbeddingEngine):
                return _error(
                    "invalid_request",
                    f"Model '{body.model}' is not an embedding model",
                    400,
                )
            output = await engine.embed(body.input)
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "embeddings": output.embeddings,
                "total_tokens": output.total_tokens,
                "dimensions": output.dimensions,
            }
        )

    @router.post("/rerank")
    async def rerank(request: Request) -> Response:
        body = await _parse(request, _RerankRequest)
        if isinstance(body, JSONResponse):
            return body
        pool = get_pool()
        try:
            engine = await pool.get_engine(body.model, _lease=True)
        except Exception as exc:
            return _exception_response(exc)
        try:
            if not isinstance(engine, RerankerEngine):
                return _error(
                    "invalid_request",
                    f"Model '{body.model}' is not a reranker model",
                    400,
                )
            output = await engine.rerank(body.query, body.documents, top_n=body.top_n)
        except Exception as exc:
            return _exception_response(exc)
        finally:
            await pool.release_engine(body.model)
        return JSONResponse(
            {
                "scores": output.scores,
                "indices": output.indices,
                "total_tokens": output.total_tokens,
            }
        )

    @router.post("/config/apply")
    async def config_apply() -> Response:
        return _error(
            "unsupported", "config/apply is not implemented by this host", 501
        )

    return router
