# SPDX-License-Identifier: Apache-2.0
"""The committed settings goldens are what the extractor produces today."""

import logging
import os
from pathlib import Path

import pytest

from tests.conformance.extract import settings

GOLDENS = Path(__file__).parent / "goldens" / "unit" / "settings"


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    assert settings.main(["--out", str(tmp_path)]) == 0
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_main_leaves_logging_and_environment_as_found(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("OMLX_SECRET_KEY", "kept")
    monkeypatch.setenv("OMLX_PORT", "9999")
    logging.disable(logging.WARNING)
    try:
        assert settings.main(["--out", str(tmp_path)]) == 0
        assert logging.root.manager.disable == logging.WARNING
    finally:
        logging.disable(logging.NOTSET)
    assert os.environ["OMLX_SECRET_KEY"] == "kept"
    assert os.environ["OMLX_PORT"] == "9999"
