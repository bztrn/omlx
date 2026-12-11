# SPDX-License-Identifier: Apache-2.0
"""Worker mode: the Python server behind the native front door."""

import os
import socket
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from omlx import cli
from omlx.settings import GlobalSettings
from omlx.worker.peer_scope import PeerScopeMiddleware, WorkerConfig

ROOT = Path(__file__).resolve().parents[1]


async def _scope_after_middleware(scope):
    seen = {}

    async def app(scope, receive, send):
        seen.update(scope)

    await PeerScopeMiddleware(app)(scope, None, None)
    return seen


def _http_scope(headers, kind="http"):
    return {
        "type": kind,
        "scheme": "ws" if kind == "websocket" else "http",
        "client": None,
        "server": None,
        "headers": headers,
    }


@pytest.mark.asyncio
async def test_peer_headers_are_removed_from_the_scope():
    scope = await _scope_after_middleware(
        _http_scope(
            [
                (b"host", b"example.test"),
                (b"x-omlx-peer", b"192.0.2.7:51000"),
                (b"x-omlx-local", b"[::1]:8000"),
                (b"x-omlx-scheme", b"https"),
                (b"accept", b"*/*"),
            ]
        )
    )
    assert scope["client"] == ("192.0.2.7", 51000)
    assert scope["server"] == ("::1", 8000)
    assert scope["scheme"] == "https"
    assert scope["headers"] == [(b"host", b"example.test"), (b"accept", b"*/*")]


@pytest.mark.asyncio
async def test_websocket_scheme_follows_the_client_connection():
    for sent, expected in ((b"http", "ws"), (b"https", "wss")):
        scope = await _scope_after_middleware(
            _http_scope([(b"x-omlx-scheme", sent)], kind="websocket")
        )
        assert scope["scheme"] == expected


@pytest.mark.asyncio
async def test_unusable_peer_headers_leave_the_scope_alone():
    scope = await _scope_after_middleware(
        _http_scope(
            [
                (b"x-omlx-peer", b"nonsense"),
                (b"x-omlx-local", b"127.0.0.1:port"),
                (b"x-omlx-scheme", b"ftp"),
            ]
        )
    )
    assert (scope["client"], scope["server"], scope["scheme"]) == (None, None, "http")
    assert scope["headers"] == []


@pytest.mark.asyncio
async def test_lifespan_passes_through_unchanged():
    scope = {"type": "lifespan", "asgi": {"version": "3.0"}}
    assert await _scope_after_middleware(scope) == scope


def test_worker_config_puts_the_middleware_outermost(tmp_path):
    async def app(scope, receive, send):
        pass

    config = WorkerConfig(app, uds=str(tmp_path / "w.sock"), lifespan="off")
    config.load()
    assert isinstance(config.loaded_app, PeerScopeMiddleware)


def _settings(tmp_path, front_door="native"):
    settings = GlobalSettings(base_path=tmp_path / "base")
    settings.server.port = 8123
    settings.server.front_door = front_door
    return settings


@pytest.fixture
def interpreter(monkeypatch, tmp_path):
    """A fake interpreter directory holding an omlx-server binary, and an empty PATH."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "omlx-server").write_text("")
    monkeypatch.setattr(sys, "executable", str(bin_dir / "python"))
    monkeypatch.setattr(
        sys, "orig_argv", [str(bin_dir / "python"), "-m", "omlx.cli", "serve"]
    )
    monkeypatch.setenv("PATH", str(tmp_path / "empty"))
    monkeypatch.setattr(os, "getpid", lambda: 4242)
    return bin_dir


def test_front_door_command_is_none_for_the_python_front_door(tmp_path, interpreter):
    settings = _settings(tmp_path, front_door="python")
    assert cli._front_door_command(settings, ["127.0.0.1"], ["127.0.0.1"]) is None


def test_front_door_command_execs_the_supervisor(tmp_path, interpreter):
    settings = _settings(tmp_path)
    command = cli._front_door_command(settings, ["127.0.0.1", "::1"], ["127.0.0.1"])
    uds = str(tmp_path / "base" / "run" / "pyhost-8123.sock")
    assert command == [
        str(interpreter / "omlx-server"),
        "--listen",
        "127.0.0.1:8123",
        "--listen",
        "[::1]:8123",
        "--upstream-uds",
        uds,
        "--log-level",
        "info",
        "--",
        str(interpreter / "python"),
        "-m",
        "omlx.cli",
        "serve",
        "--worker",
        "--uds",
        uds,
        "--supervisor-pid",
        "4242",
    ]


def test_front_door_command_terminates_tls_in_the_front_door(tmp_path, interpreter):
    settings = _settings(tmp_path)
    settings.tls.enabled = True
    settings.tls.port = 8443
    settings.tls.cert_file = "~/certs/cert.pem"
    settings.tls.key_file = "/etc/omlx/key.pem"
    command = cli._front_door_command(settings, ["127.0.0.1"], ["0.0.0.0"])
    assert command[1:11] == [
        "--listen",
        "127.0.0.1:8123",
        "--tls-listen",
        "0.0.0.0:8443",
        "--tls-cert",
        str(Path("~/certs/cert.pem").expanduser()),
        "--tls-key",
        "/etc/omlx/key.pem",
        "--upstream-uds",
        str(tmp_path / "base" / "run" / "pyhost-8123.sock"),
    ]


def test_front_door_command_finds_the_binary_on_path(
    tmp_path, interpreter, monkeypatch
):
    (interpreter / "omlx-server").unlink()
    on_path = tmp_path / "tools"
    on_path.mkdir()
    binary = on_path / "omlx-server"
    binary.write_text("")
    binary.chmod(0o755)
    monkeypatch.setenv("PATH", str(on_path))
    command = cli._front_door_command(_settings(tmp_path), ["127.0.0.1"], [])
    assert command[0] == str(binary)


def test_a_missing_binary_falls_back_to_the_python_server(
    tmp_path, interpreter, capsys
):
    (interpreter / "omlx-server").unlink()
    assert cli._front_door_command(_settings(tmp_path), ["127.0.0.1"], []) is None
    assert capsys.readouterr().out == (
        "Warning: server.front_door is native but omlx-server is not installed "
        "(run `make native`); using the Python server\n"
    )


def test_a_socket_path_too_long_falls_back_to_the_python_server(
    tmp_path, interpreter, capsys
):
    settings = _settings(tmp_path)
    settings.base_path = tmp_path / ("b" * 120)
    uds = settings.base_path / "run" / "pyhost-8123.sock"
    assert cli._front_door_command(settings, ["127.0.0.1"], []) is None
    assert capsys.readouterr().out == (
        f"Warning: {uds} is too long for a Unix socket; using the Python server\n"
    )


def test_front_door_command_creates_a_private_run_directory(tmp_path, interpreter):
    settings = _settings(tmp_path)
    run_dir = tmp_path / "base" / "run"
    run_dir.mkdir(parents=True)
    run_dir.chmod(0o755)
    cli._front_door_command(settings, ["127.0.0.1"], [])
    assert stat.S_IMODE(run_dir.stat().st_mode) == 0o700


def test_worker_socket_is_private_and_replaces_a_stale_file(tmp_path):
    uds = tmp_path / "pyhost.sock"
    uds.write_text("left over from a crash")
    config, sockets = cli._bind_worker_socket(str(uds), log_level="warning")
    try:
        assert config.uds == str(uds)
        assert [s.family for s in sockets] == [socket.AF_UNIX]
        mode = uds.stat().st_mode
        assert stat.S_ISSOCK(mode)
        assert stat.S_IMODE(mode) == 0o600
    finally:
        for s in sockets:
            s.close()


def test_lifeline_eof_exits_the_worker():
    child = subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import threading\n"
            "from omlx.cli import _watch_lifeline\n"
            "_watch_lifeline()\n"
            "print('ready', flush=True)\n"
            "threading.Event().wait()\n",
        ],
        cwd=ROOT,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    assert child.stdout.readline() == "ready\n"
    child.stdin.close()
    assert child.wait(timeout=20) == 1


@pytest.mark.parametrize(
    "flags",
    [
        ["--worker"],
        ["--worker", "--uds", "/tmp/w.sock"],
        ["--worker", "--supervisor-pid", "1"],
    ],
)
def test_worker_needs_its_socket_and_supervisor(monkeypatch, capsys, flags):
    monkeypatch.setattr(sys, "argv", ["omlx", "serve", *flags])
    with pytest.raises(SystemExit) as exited:
        cli.main()
    assert exited.value.code == 2
    assert capsys.readouterr().err.endswith(
        "error: --worker requires --uds and --supervisor-pid\n"
    )
