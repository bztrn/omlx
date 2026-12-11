# SPDX-License-Identifier: Apache-2.0
"""Restore the client connection of requests that arrive through the front door."""

from __future__ import annotations

import uvicorn

PEER_HEADER = b"x-omlx-peer"
LOCAL_HEADER = b"x-omlx-local"
SCHEME_HEADER = b"x-omlx-scheme"

_SCHEMES = {
    ("http", b"http"): "http",
    ("http", b"https"): "https",
    ("websocket", b"http"): "ws",
    ("websocket", b"https"): "wss",
}


def _address(value: bytes | None) -> tuple[str, int] | None:
    if value is None:
        return None
    host, _, port = value.decode("latin-1").rpartition(":")
    if not host or not port.isdigit():
        return None
    return host.removeprefix("[").removesuffix("]"), int(port)


class PeerScopeMiddleware:
    """ASGI middleware that moves the front door's peer headers into the scope.

    The front door accepts the client connection and reaches this process over
    a Unix socket, where the ASGI server knows neither address. On every
    request the front door replaces ``x-omlx-peer``, ``x-omlx-local`` and
    ``x-omlx-scheme`` with the facts of the connection it accepted. This
    middleware removes the three headers and sets ``scope["client"]``,
    ``scope["server"]`` and ``scope["scheme"]`` from them, so the application
    sees the request as if it had accepted the connection itself.
    """

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] not in ("http", "websocket"):
            await self.app(scope, receive, send)
            return
        found = {}
        headers = []
        for name, value in scope["headers"]:
            if name in (PEER_HEADER, LOCAL_HEADER, SCHEME_HEADER):
                found[name] = value
            else:
                headers.append((name, value))
        scope = {**scope, "headers": headers}
        peer = _address(found.get(PEER_HEADER))
        if peer is not None:
            scope["client"] = peer
        local = _address(found.get(LOCAL_HEADER))
        if local is not None:
            scope["server"] = local
        scheme = _SCHEMES.get((scope["type"], found.get(SCHEME_HEADER)))
        if scheme is not None:
            scope["scheme"] = scheme
        await self.app(scope, receive, send)


class WorkerConfig(uvicorn.Config):
    """uvicorn configuration for a worker behind the front door."""

    def load(self) -> None:
        super().load()
        # Outermost, so uvicorn's forwarded-header handling judges the real peer.
        self.loaded_app = PeerScopeMiddleware(self.loaded_app)
