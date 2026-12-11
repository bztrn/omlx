# SPDX-License-Identifier: Apache-2.0
"""The committed session_tokens goldens are what the extractor produces today."""

import os
from pathlib import Path

import pytest

from tests.conformance.extract import session_tokens

GOLDENS = Path(__file__).parent / "goldens" / "unit" / "session_tokens"


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    assert session_tokens.main(["--out", str(tmp_path)]) == 0
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_main_leaves_the_environment_as_found(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("OMLX_SECRET_KEY", "kept")
    assert session_tokens.main(["--out", str(tmp_path)]) == 0
    assert os.environ["OMLX_SECRET_KEY"] == "kept"
