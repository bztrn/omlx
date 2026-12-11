# SPDX-License-Identifier: Apache-2.0
"""The committed settings goldens are what the extractor produces today."""

from pathlib import Path

from tests.conformance.extract import settings

GOLDENS = Path(__file__).parent / "goldens" / "unit" / "settings"


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    assert settings.main(["--out", str(tmp_path)]) == 0
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name
