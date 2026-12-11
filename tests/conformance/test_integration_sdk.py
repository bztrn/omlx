# SPDX-License-Identifier: Apache-2.0
"""The official OpenAI and Anthropic clients see the same answers through the front door.

The clients are the TypeScript packages pinned in ``tests/conformance/sdk``,
run with node's type stripping. The Python packages of these clients are not
dependencies of this project, so they are not used here.
"""

import json
import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest

from tests.conformance.live import API_KEY, MODEL_ID, LiveServer, live_pair
from tests.conformance.native_bin import native_binary

SDK_DIR = Path(__file__).resolve().parent / "sdk"
SDK_FILES = ("package.json", "package-lock.json", "check.ts")
NODE_MINIMUM = "22.18 (23.6 on the 23 line)"


def strips_types(version: str) -> bool:
    """Whether node ``version`` (``vX.Y.Z``) runs ``check.ts`` without flags.

    Type stripping is on by default from node 22.18 and 23.6.
    """
    major, minor = (int(part) for part in version.lstrip("v").split(".")[:2])
    if major == 23:
        return minor >= 6
    return (major, minor) >= (22, 18)


@pytest.fixture(scope="module")
def sdk():
    """A temporary copy of the SDK check with its locked packages installed."""
    node, npm = shutil.which("node"), shutil.which("npm")
    if node is None or npm is None:
        pytest.skip("node and npm are not installed")
    version = subprocess.run(
        [node, "--version"], capture_output=True, text=True, check=True
    ).stdout.strip()
    if not strips_types(version):
        pytest.skip(
            f"node {version} cannot run check.ts; its built-in TypeScript "
            f"support needs node {NODE_MINIMUM} or newer"
        )
    with tempfile.TemporaryDirectory(prefix="omlx-sdk-") as directory:
        for name in SDK_FILES:
            shutil.copy(SDK_DIR / name, directory)
        install = subprocess.run(
            [npm, "ci", "--no-audit", "--no-fund"],
            cwd=directory,
            capture_output=True,
            text=True,
            timeout=600,
        )
        if install.returncode != 0:
            pytest.fail(f"npm ci failed:\n{install.stderr}", pytrace=False)
        yield node, Path(directory)


@pytest.fixture(scope="module")
def servers():
    front_door = native_binary("omlx-server")
    with (
        tempfile.TemporaryDirectory(prefix="live", dir="/tmp") as directory,
        live_pair(Path(directory), front_door) as pair,
    ):
        yield pair


def observed(sdk, server: LiveServer) -> dict:
    node, directory = sdk
    result = subprocess.run(
        [node, "check.ts", server.base_url, API_KEY, MODEL_ID],
        cwd=directory,
        capture_output=True,
        text=True,
        timeout=300,
    )
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def test_official_clients_see_the_same_answers_through_the_front_door(sdk, servers):
    direct, door = servers
    expected = observed(sdk, direct)
    assert observed(sdk, door) == expected
    text = expected["chat"]["text"]
    assert len(text.split()) == 8
    assert expected == {
        "models": [MODEL_ID],
        "chat": {"text": text, "finish_reason": "length", "usage": [6, 8]},
        "chat_stream": {"text": text, "finish_reason": "length", "usage": [6, 8]},
        "messages": {"text": text, "stop_reason": "max_tokens", "usage": [6, 8]},
        "messages_stream": {"text": text, "stop_reason": "max_tokens"},
    }


@pytest.mark.parametrize(
    ("version", "strips"),
    [
        ("v20.19.0", False),
        ("v22.5.1", False),
        ("v22.17.9", False),
        ("v22.18.0", True),
        ("v22.23.5", True),
        ("v23.5.0", False),
        ("v23.6.0", True),
        ("v24.0.0", True),
    ],
)
def test_node_versions_that_run_check_ts(version, strips):
    assert strips_types(version) is strips
