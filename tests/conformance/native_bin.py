# SPDX-License-Identifier: Apache-2.0
"""Build a native binary for the tests that run it."""

import functools
import shutil
import subprocess
from pathlib import Path

import pytest

NATIVE_DIR = Path(__file__).resolve().parents[2] / "native"


@functools.cache
def native_binary(crate: str) -> Path:
    """Build ``crate`` in ``native/`` and return the path of its debug binary.

    The test is skipped when cargo is not installed and fails when the build
    fails, so a missing or stale binary never decides the result.
    """
    cargo = shutil.which("cargo")
    if cargo is None:
        pytest.skip("cargo is not installed")
    build = subprocess.run(
        [cargo, "build", "--locked", "-p", crate],
        cwd=NATIVE_DIR,
        capture_output=True,
        text=True,
        check=False,
    )
    if build.returncode != 0:
        pytest.fail(f"cargo build -p {crate} failed:\n{build.stderr}", pytrace=False)
    return NATIVE_DIR / "target" / "debug" / crate
