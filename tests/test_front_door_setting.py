# SPDX-License-Identifier: Apache-2.0
"""The server.front_door setting, and the supervisor pid a worker reports."""

import asyncio
import os
import signal
import sys
from types import SimpleNamespace

import pytest
from fastapi import HTTPException, Response

from omlx import server
from omlx.admin import routes as admin_routes
from omlx.settings import FRONT_DOORS, GlobalSettings, ServerSettings
from omlx.utils import gpu_power
from omlx.utils.gpu_power import GpuPowerLimiter


class FakeCap:
    supported = True

    def __init__(self):
        self.writes = []

    def read_mw(self):
        return 181795

    def write_mw(self, milliwatts):
        self.writes.append(milliwatts)
        return True


def test_front_door_defaults_to_python_and_round_trips():
    assert FRONT_DOORS == ("python", "native")
    assert ServerSettings().front_door == "python"
    assert ServerSettings.from_dict({}).front_door == "python"
    native = ServerSettings.from_dict({"front_door": "native"})
    assert native.front_door == "native"
    assert native.to_dict()["front_door"] == "native"


def test_an_unknown_front_door_is_a_validation_error(tmp_path):
    settings = GlobalSettings(base_path=tmp_path)
    assert settings.validate() == []
    settings.server.front_door = "rust"
    assert settings.validate() == [
        "Invalid front_door: rust (must be one of ['python', 'native'])"
    ]


@pytest.fixture
def admin_settings(monkeypatch, tmp_path):
    settings = GlobalSettings(base_path=tmp_path)
    monkeypatch.setitem(
        sys.modules, "omlx.server", SimpleNamespace(_server_state=SimpleNamespace())
    )
    monkeypatch.setattr(admin_routes, "_get_global_settings", lambda: settings)

    async def save(_settings):
        return None

    monkeypatch.setattr(admin_routes, "_save_global_settings_async", save)
    return settings


@pytest.mark.asyncio
async def test_admin_api_stores_the_front_door(admin_settings):
    result = await admin_routes.update_global_settings(
        admin_routes.GlobalSettingsRequest(front_door="native"), is_admin=True
    )
    assert admin_settings.server.front_door == "native"
    assert "front_door" not in result["runtime_applied"]
    response = admin_routes._global_settings_response(admin_settings)
    assert response["server"]["front_door"] == "native"


@pytest.mark.asyncio
async def test_admin_api_rejects_an_unknown_front_door(admin_settings):
    with pytest.raises(HTTPException) as raised:
        await admin_routes.update_global_settings(
            admin_routes.GlobalSettingsRequest(front_door="rust"), is_admin=True
        )
    assert raised.value.status_code == 400
    assert raised.value.detail == (
        "Invalid front_door: rust (must be one of ['python', 'native'])"
    )
    assert admin_settings.server.front_door == "python"


@pytest.mark.asyncio
async def test_health_reports_the_supervisor_pid(monkeypatch):
    monkeypatch.setattr(server._server_state, "pinned_preload_complete", True)
    monkeypatch.setattr(server._server_state, "supervisor_pid", None)
    assert (await server.health(Response()))["pid"] == os.getpid()
    monkeypatch.setattr(server._server_state, "supervisor_pid", 4242)
    assert (await server.health(Response()))["pid"] == 4242


@pytest.mark.asyncio
async def test_restart_signals_the_supervisor(monkeypatch):
    monkeypatch.setattr(server._server_state, "supervisor_pid", 4242)
    sent = asyncio.Event()
    calls = []

    def kill(pid, number):
        calls.append((pid, number))
        sent.set()

    monkeypatch.setattr(admin_routes.os, "kill", kill)
    admin_routes._schedule_self_terminate(delay=0)
    await asyncio.wait_for(sent.wait(), timeout=5)
    assert calls == [(4242, signal.SIGTERM)]


@pytest.mark.asyncio
async def test_gpu_power_marker_names_the_owner_pid(tmp_path):
    owner = os.getppid()
    limiter = GpuPowerLimiter(
        tmp_path,
        cap=FakeCap(),
        release_delay_s=60,
        check_interval_s=60,
        owner_pid=owner,
    )
    limiter.acquire(20)
    assert (tmp_path / gpu_power.MARKER_NAME).read_text() == str(owner)
    await limiter.close()


def test_recover_removes_the_cap_of_its_own_owner_pid(tmp_path):
    # A live process holds the marker: another server keeps it, its own worker does not.
    marker = tmp_path / gpu_power.MARKER_NAME
    owner = os.getppid()
    marker.write_text(str(owner))
    cap = FakeCap()
    GpuPowerLimiter(tmp_path, cap=cap).recover()
    assert cap.writes == []
    GpuPowerLimiter(tmp_path, cap=cap, owner_pid=owner).recover()
    assert cap.writes == [-1000]
    assert not marker.exists()
