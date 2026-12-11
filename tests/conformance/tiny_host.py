# SPDX-License-Identifier: Apache-2.0
"""The real pool with the tiny model, serving EWP and the public API on a Unix socket.

Run as ``python -m tests.conformance.tiny_host DIR SOCKET``. Loading a real
engine installs process-wide patches (SDPA routes, kernels, model loaders), so
tests run this host in a child process. The child prints ``ready`` once the
socket listens and serves until its standard input closes.
"""

import sys
from pathlib import Path

from fastapi import FastAPI

import omlx.server as server
from omlx.engine_pool import EnginePool
from omlx.worker.ewp_host import create_ewp_router
from tests.conformance.recorder import serve_on_uds
from tests.conformance.tiny_model import MODEL_ID, build_tiny_model

READY = "ready"


def main(directory: Path, socket: Path) -> None:
    build_tiny_model(directory / "models")
    pool = EnginePool()
    pool.discover_models([str(directory / "models")])
    server._server_state.engine_pool = pool
    server._server_state.default_model = MODEL_ID
    app = FastAPI()
    app.include_router(create_ewp_router(lambda: pool))

    @app.post("/_test/shutdown")
    async def shutdown() -> None:
        await pool.shutdown()

    app.mount("/", server.app)
    with serve_on_uds(app, socket):
        print(READY, flush=True)
        sys.stdin.read()


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
