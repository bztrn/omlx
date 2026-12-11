# SPDX-License-Identifier: Apache-2.0
"""``omlx.cli`` with a probe that records when the app receives ``http.disconnect``.

Run as ``python -m tests.conformance.probe_serve serve ...`` with the arguments
of ``omlx serve``. Every ASGI app that uvicorn loads in this process, the
direct server and the worker behind the front door alike, is wrapped in
``DisconnectProbe``. ``GET /_probe/disconnects?after=N`` answers once more than
``N`` disconnects of ``/v1/chat/completions`` requests have been seen, with the
``CLOCK_MONOTONIC`` time in nanoseconds of each, as a JSON list.
"""

import asyncio
import json
import time
from urllib.parse import parse_qs

import uvicorn

from omlx.cli import main

PROBE_PATH = "/_probe/disconnects"
WATCHED_PATH = "/v1/chat/completions"


class DisconnectProbe:
    """ASGI middleware that timestamps ``http.disconnect`` for watched requests."""

    def __init__(self, app) -> None:
        self.app = app
        self.times: list[int] = []
        self.changed = asyncio.Condition()

    async def __call__(self, scope, receive, send) -> None:
        if scope["type"] != "http":
            await self.app(scope, receive, send)
        elif scope["path"] == PROBE_PATH:
            await self.answer(scope, send)
        elif scope["path"] == WATCHED_PATH:
            await self.app(scope, self.watch(receive), send)
        else:
            await self.app(scope, receive, send)

    def watch(self, receive):
        async def watched():
            message = await receive()
            if message["type"] == "http.disconnect":
                self.times.append(time.monotonic_ns())
                async with self.changed:
                    self.changed.notify_all()
            return message

        return watched

    async def answer(self, scope, send) -> None:
        query = parse_qs(scope["query_string"].decode("ascii"))
        after = int(query.get("after", ["0"])[0])
        async with self.changed:
            await self.changed.wait_for(lambda: len(self.times) > after)
        body = json.dumps(self.times).encode()
        await send(
            {
                "type": "http.response.start",
                "status": 200,
                "headers": [(b"content-type", b"application/json")],
            }
        )
        await send({"type": "http.response.body", "body": body})


_load = uvicorn.Config.load


def _load_with_probe(config: uvicorn.Config) -> None:
    _load(config)
    config.loaded_app = DisconnectProbe(config.loaded_app)


if __name__ == "__main__":
    uvicorn.Config.load = _load_with_probe
    main()
