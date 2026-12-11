# SPDX-License-Identifier: Apache-2.0
"""Worker mode: the Python server behind the native front door."""

import errno
import json
import os
import signal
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
    (bin_dir / "omlx-server").chmod(0o755)
    monkeypatch.setattr(sys, "executable", str(bin_dir / "python"))
    monkeypatch.setattr(
        sys, "orig_argv", [str(bin_dir / "python"), "-m", "omlx.cli", "serve"]
    )
    monkeypatch.setenv("PATH", str(tmp_path / "empty"))
    monkeypatch.setattr(os, "getpid", lambda: 4242)
    return bin_dir


def test_front_door_binary_is_none_for_the_python_front_door(tmp_path, interpreter):
    assert cli._front_door_binary(_settings(tmp_path, front_door="python")) is None


def test_front_door_command_execs_the_supervisor(tmp_path, interpreter):
    settings = _settings(tmp_path)
    binary = cli._front_door_binary(settings)
    command = cli._front_door_command(
        binary, settings, ["127.0.0.1", "::1"], ["127.0.0.1"]
    )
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
    binary = cli._front_door_binary(settings)
    command = cli._front_door_command(binary, settings, ["127.0.0.1"], ["0.0.0.0"])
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
    assert cli._front_door_binary(_settings(tmp_path)) == binary


def test_a_missing_binary_falls_back_to_the_python_server(
    tmp_path, interpreter, capsys
):
    (interpreter / "omlx-server").unlink()
    assert cli._front_door_binary(_settings(tmp_path)) is None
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
    assert cli._front_door_binary(settings) is None
    assert capsys.readouterr().out == (
        f"Warning: {uds} is too long for a Unix socket; using the Python server\n"
    )


def test_front_door_command_creates_a_private_run_directory(tmp_path, interpreter):
    settings = _settings(tmp_path)
    run_dir = tmp_path / "base" / "run"
    run_dir.mkdir(parents=True)
    run_dir.chmod(0o755)
    cli._front_door_command(interpreter / "omlx-server", settings, ["127.0.0.1"], [])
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


class _ServeStopError(Exception):
    """Ends serve_command where a test has seen what it needs."""


@pytest.fixture
def serve(tmp_path, monkeypatch, interpreter):
    """Run `omlx serve` in-process against a base path with latest transformers 9.9.9.

    The release is enabled and installed; os.execv, the bind of either server and
    everything that would outlive the test are stubbed. Records the execv calls and
    the _activate_runtimes calls.
    """
    from omlx import settings as settings_module
    from omlx.torch_runtime import latest_transformers

    base = tmp_path / "base"
    folder = base / "runtimes" / "transformers-9.9.9"
    (folder / "site-packages").mkdir(parents=True)
    (folder / "installed.json").write_text(
        json.dumps(
            {
                "version": "9.9.9",
                "packages": [],
                "bundle": latest_transformers(base)._bundle_id(),
            }
        )
    )
    (base / "settings.json").write_text(
        json.dumps(
            {
                "server": {"front_door": "native", "port": 8123},
                "integrations": {"latest_transformers_enabled": True},
            }
        )
    )
    calls = {"execv": [], "activate": 0, "execv_errors": []}

    def execv(path, argv):
        calls["execv"].append(argv)
        if calls["execv_errors"]:
            raise calls["execv_errors"].pop(0)
        raise _ServeStopError

    def activate(settings):
        calls["activate"] += 1
        return activate_runtimes(settings)

    def stop(*args, **kwargs):
        raise _ServeStopError

    activate_runtimes = cli._activate_runtimes
    environ = dict(os.environ)
    handlers = {s: signal.getsignal(s) for s in (signal.SIGTERM, signal.SIGINT)}
    monkeypatch.setattr(sys, "path", list(sys.path))
    monkeypatch.setattr(settings_module, "_global_settings", None)
    monkeypatch.setattr(os, "execv", execv)
    monkeypatch.setattr(cli, "_activate_runtimes", activate)
    monkeypatch.setattr(cli, "_watch_lifeline", lambda: None)
    monkeypatch.setattr(cli, "_bind_worker_socket", stop)
    monkeypatch.setattr("uvicorn.Config.bind_socket", stop)
    monkeypatch.setattr("omlx.process_title.set_process_title", lambda: None)
    monkeypatch.setattr(
        "omlx.logging_config.configure_file_logging", lambda **kwargs: None
    )
    monkeypatch.setattr("faulthandler.enable", lambda *args, **kwargs: None)

    def run(*flags):
        latest_transformers.cache_clear()
        monkeypatch.setattr(
            sys, "argv", ["omlx", "serve", "--base-path", str(base), *flags]
        )
        with pytest.raises(_ServeStopError):
            cli.main()

    run.base = base
    run.calls = calls
    yield run
    latest_transformers.cache_clear()
    os.environ.clear()
    os.environ.update(environ)
    for signum, handler in handlers.items():
        signal.signal(signum, handler)


def _boot_record(base):
    path = base / "runtimes" / "transformers-boot.json"
    return json.loads(path.read_text()) if path.exists() else None


def _latest_enabled(base):
    saved = json.loads((base / "settings.json").read_text())
    return saved["integrations"]["latest_transformers_enabled"]


def test_serve_execs_the_front_door_before_activating_latest_transformers(serve):
    serve()
    assert [argv[0] for argv in serve.calls["execv"]] == [
        str(Path(sys.executable).with_name("omlx-server"))
    ]
    assert _boot_record(serve.base) is None
    assert _latest_enabled(serve.base) is True
    assert serve.calls["activate"] == 0

    worker = serve.calls["execv"][0][serve.calls["execv"][0].index("--") + 1 :]
    flags = worker[worker.index("--worker") :]
    flags[flags.index("--supervisor-pid") + 1] = str(os.getppid())
    serve(*flags)
    assert serve.calls["activate"] == 1
    assert _boot_record(serve.base) == {"state": "pending", "version": "9.9.9"}
    assert _latest_enabled(serve.base) is True


def test_a_binary_that_is_not_executable_is_not_chosen(serve, interpreter, capsys):
    (interpreter / "omlx-server").chmod(0o644)
    serve()
    assert serve.calls["execv"] == []
    assert serve.calls["activate"] == 1
    assert (
        "Warning: server.front_door is native but omlx-server is not installed "
        "(run `make native`); using the Python server\n"
    ) in capsys.readouterr().out


def test_a_front_door_that_cannot_be_executed_restarts_as_the_python_server(
    serve, interpreter, capsys
):
    binary = str(interpreter / "omlx-server")
    serve.calls["execv_errors"].append(
        OSError(errno.ENOEXEC, os.strerror(errno.ENOEXEC))
    )
    serve()
    restart = [sys.executable, *sys.orig_argv[1:], "--no-front-door"]
    assert [argv[0] for argv in serve.calls["execv"]] == [binary, sys.executable]
    assert serve.calls["execv"][1] == restart
    assert serve.calls["activate"] == 0
    assert capsys.readouterr().out.endswith(
        f"Warning: {binary} could not be started ([Errno 8] Exec format error); "
        "using the Python server\n"
    )

    serve("--no-front-door")
    assert len(serve.calls["execv"]) == 2
    assert serve.calls["activate"] == 1
    assert _boot_record(serve.base) == {"state": "pending", "version": "9.9.9"}
    assert "Binding server at http://127.0.0.1:8123\n" in capsys.readouterr().out


@pytest.mark.parametrize("pid", [-1, 0, 1, 778])
def test_worker_refuses_a_supervisor_that_is_not_its_parent(monkeypatch, capsys, pid):
    monkeypatch.setattr(os, "getppid", lambda: 777)
    monkeypatch.setattr(cli, "serve_command", lambda args: pytest.fail("served"))
    flags = ["--worker", "--uds", "/tmp/w.sock", "--supervisor-pid", str(pid)]
    monkeypatch.setattr(sys, "argv", ["omlx", "serve", *flags])
    with pytest.raises(SystemExit) as exited:
        cli.main()
    assert exited.value.code == 2
    assert capsys.readouterr().err.endswith(
        "error: --supervisor-pid must be the pid of the process that started "
        "the worker\n"
    )


def test_worker_accepts_its_parent_as_the_supervisor(monkeypatch):
    served = []
    monkeypatch.setattr(os, "getppid", lambda: 777)
    monkeypatch.setattr(cli, "serve_command", served.append)
    flags = ["--worker", "--uds", "/tmp/w.sock", "--supervisor-pid", "777"]
    monkeypatch.setattr(sys, "argv", ["omlx", "serve", *flags])
    cli.main()
    assert [args.supervisor_pid for args in served] == [777]
