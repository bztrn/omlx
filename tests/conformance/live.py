# SPDX-License-Identifier: Apache-2.0
"""Real ``omlx serve`` processes with the tiny model, for the integration gates.

A live server runs in its own temporary base directory on an ephemeral port,
directly or behind the native front door (``server.front_door = "native"``),
and is torn down by pid. Readiness is polled on ``/health``.
"""

import contextlib
import json
import os
import signal
import socket
import subprocess
import sys
import time
from collections.abc import Iterator, Sequence
from dataclasses import dataclass, field
from pathlib import Path

import httpx
import pytest

from tests.conformance.tiny_model import MODEL_ID, build_tiny_model

REPO_ROOT = Path(__file__).resolve().parents[2]
API_KEY = "sk-omlx-live-0123456789"
READY_SECONDS = 180.0
STOP_SECONDS = 60.0
POLL_SECONDS = 0.05


def free_port() -> int:
    """Return a TCP port on 127.0.0.1 that nothing listens on right now."""
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def shadowing_binary(built: Path, interpreter: Path) -> Path | None:
    """The ``omlx-server`` next to ``interpreter`` when it is not ``built``.

    ``omlx serve`` prefers that file to the one on ``PATH``, so a stale
    ``make native`` install would otherwise be tested instead of ``built``.
    """
    installed = interpreter.with_name("omlx-server")
    if installed.exists() and not installed.samefile(built):
        return installed
    return None


def refuse_shadowing(front_door: Path) -> None:
    """Fail the test when an installed ``omlx-server`` would shadow ``front_door``."""
    shadow = shadowing_binary(front_door, Path(sys.executable))
    if shadow is not None:
        pytest.fail(
            f"{shadow} would be used instead of {front_door}. Remove it before "
            f"running the live gates (rm {shadow}); running `make native` again "
            "cannot help, because it installs a copy of a release build. Run "
            "`make native` afterwards if you want the installed front door back.",
            pytrace=False,
        )


@dataclass(frozen=True)
class Process:
    """One row of ``ps``: a process, its parent, state and start time."""

    pid: int
    ppid: int
    state: str
    started: str

    @property
    def zombie(self) -> bool:
        return self.state.startswith("Z")


def processes() -> dict[int, Process]:
    """Every process on the machine by pid, from one ``ps`` call.

    The ``ps -A -o`` form and the ``lstart`` column exist on macOS and Linux.
    """
    listing = subprocess.run(
        ["ps", "-A", "-o", "pid=,ppid=,stat=,lstart="],
        capture_output=True,
        text=True,
        check=True,
        env={**os.environ, "LC_ALL": "C"},
    ).stdout
    table = {}
    for line in listing.splitlines():
        pid, ppid, state, started = line.split(maxsplit=3)
        table[int(pid)] = Process(int(pid), int(ppid), state, started)
    return table


def running(pid: int, started: str | None = None) -> Process | None:
    """Process ``pid`` unless it has ended, is a zombie or is not the one started then.

    ``started`` is the ``lstart`` of the process the caller recorded; a
    different start time means the pid now belongs to another process.
    """
    found = processes().get(pid)
    if found is None or found.zombie:
        return None
    if started is not None and found.started != started:
        return None
    return found


def wait_gone(pid: int, seconds: float, started: str | None = None) -> bool:
    """Wait until process ``pid`` has ended; False when it outlives ``seconds``.

    The process need not be a child of this one, so no event announces its
    end on every platform; ``ps`` is polled until the deadline.
    """
    deadline = time.monotonic() + seconds
    while running(pid, started) is not None:
        if time.monotonic() >= deadline:
            return False
        time.sleep(POLL_SECONDS)
    return True


def child_pids(pid: int) -> set[int]:
    """The children of process ``pid``; empty once it has ended."""
    return {child.pid for child in processes().values() if child.ppid == pid}


def parent_pid(pid: int) -> int:
    """The parent of process ``pid``."""
    found = processes().get(pid)
    if found is None:
        raise ProcessLookupError(pid)
    return found.ppid


@dataclass
class LiveServer:
    """One running ``omlx serve`` and what the tests need to reach it."""

    process: subprocess.Popen
    base: Path
    port: int
    front_door: bool
    log: Path
    worker_pid: int = field(init=False, default=0)
    killed: list[int] = field(init=False, default_factory=list)

    @property
    def pid(self) -> int:
        return self.process.pid

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def worker_socket(self) -> Path:
        return self.base / "run" / f"pyhost-{self.port}.sock"

    def client(self, **options) -> httpx.Client:
        """An HTTP client for the public port that sends the API key.

        Caller ``headers`` are merged over the authorization header.
        """
        headers = httpx.Headers({"authorization": f"Bearer {API_KEY}"})
        headers.update(options.pop("headers", None))
        return httpx.Client(
            base_url=self.base_url,
            headers=headers,
            timeout=options.pop("timeout", 60),
            **options,
        )

    def engine_client(self) -> httpx.Client:
        """An HTTP client for the worker socket (front door mode only)."""
        return httpx.Client(
            transport=httpx.HTTPTransport(uds=str(self.worker_socket)),
            base_url="http://pyhost",
            timeout=60,
        )

    def wait_ready(self) -> None:
        deadline = time.monotonic() + READY_SECONDS
        with httpx.Client(base_url=self.base_url, timeout=5) as client:
            while time.monotonic() < deadline:
                with contextlib.suppress(httpx.TransportError):
                    if client.get("/health").status_code == 200:
                        break
                try:
                    self.process.wait(timeout=0.1)
                except subprocess.TimeoutExpired:
                    continue
                pytest.fail(
                    f"omlx serve exited with {self.process.returncode}:\n"
                    + self.log.read_text(errors="replace"),
                    pytrace=False,
                )
            else:
                self.stop()
                pytest.fail(
                    f"omlx serve was not ready in {READY_SECONDS} s:\n"
                    + self.log.read_text(errors="replace"),
                    pytrace=False,
                )
        if self.front_door:
            with self.engine_client() as engine:
                self.worker_pid = engine.get("/_engine/v1/hello").json()["pid"]
        else:
            self.worker_pid = self.pid

    def stop(self) -> int:
        """SIGTERM the server, wait for it and its children; return the exit status.

        A process that outlives ``STOP_SECONDS`` is SIGKILLed and its pid is
        recorded in ``killed``; a graceful shutdown leaves ``killed`` empty.
        A child is SIGKILLed only while ``ps`` still shows the start time
        recorded before the SIGTERM, so a process that reused its pid is
        never signalled.
        """
        table = processes()
        pids = child_pids(self.pid) | ({self.worker_pid} - {0, self.pid})
        workers = {pid: table[pid].started for pid in pids if pid in table}
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(timeout=STOP_SECONDS)
            except subprocess.TimeoutExpired:
                self.killed.append(self.pid)
                self.process.kill()
                self.process.wait()
        for pid, started in workers.items():
            if not wait_gone(pid, STOP_SECONDS, started):
                self.killed.append(pid)
                with contextlib.suppress(ProcessLookupError):
                    os.kill(pid, signal.SIGKILL)
        return self.process.returncode


def write_settings(base: Path, front_door: bool) -> None:
    base.mkdir(parents=True, exist_ok=True)
    settings = {
        "server": {"front_door": "native" if front_door else "python"},
        "auth": {"api_key": API_KEY},
    }
    (base / "settings.json").write_text(json.dumps(settings), encoding="utf-8")


def start_server(
    directory: Path,
    models: Path,
    *,
    front_door: Path | None = None,
    module: str = "omlx.cli",
    module_args: Sequence[str] = (),
) -> LiveServer:
    """Start ``python -m <module> <module_args> serve`` for the models in ``models``.

    With ``front_door`` (the ``omlx-server`` binary) the server runs behind the
    native front door. The caller waits with ``wait_ready`` and ends it with
    ``stop``.
    """
    if front_door is not None:
        refuse_shadowing(front_door)
    port = free_port()
    base = directory / ("front-door" if front_door else "direct")
    write_settings(base, front_door is not None)
    log = base / "serve.log"
    env = {**os.environ, "HF_HUB_OFFLINE": "1"}
    if front_door is not None:
        env["PATH"] = os.pathsep.join([str(front_door.parent), env.get("PATH", "")])
    with log.open("wb") as output:
        process = subprocess.Popen(
            [
                sys.executable,
                "-m",
                module,
                *module_args,
                "serve",
                "--base-path",
                str(base),
                "--port",
                str(port),
                "--model-dir",
                str(models),
            ],
            cwd=REPO_ROOT,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=output,
            stderr=subprocess.STDOUT,
        )
    return LiveServer(process, base, port, front_door is not None, log)


@contextlib.contextmanager
def live_pair(
    directory: Path,
    front_door: Path,
    *,
    module: str = "omlx.cli",
    module_args: Sequence[str] = (),
) -> Iterator[tuple[LiveServer, LiveServer]]:
    """A direct server and one behind the front door, both with the tiny model."""
    refuse_shadowing(front_door)
    models = directory / "models"
    build_tiny_model(models)
    servers: list[LiveServer] = []
    try:
        servers.append(
            start_server(directory, models, module=module, module_args=module_args)
        )
        servers.append(
            start_server(
                directory,
                models,
                front_door=front_door,
                module=module,
                module_args=module_args,
            )
        )
        for server in servers:
            server.wait_ready()
        yield servers[0], servers[1]
    finally:
        for server in servers:
            server.stop()


__all__ = [
    "API_KEY",
    "MODEL_ID",
    "LiveServer",
    "Process",
    "child_pids",
    "free_port",
    "live_pair",
    "parent_pid",
    "processes",
    "running",
    "shadowing_binary",
    "start_server",
    "wait_gone",
]
