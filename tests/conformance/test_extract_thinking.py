# SPDX-License-Identifier: Apache-2.0
"""The thinking golden extractor reproduces the committed goldens."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UNIT = "thinking"
GOLDENS = ROOT / "tests" / "conformance" / "goldens" / "unit" / UNIT


def test_extractor_reproduces_goldens(tmp_path):
    subprocess.run(
        [
            sys.executable,
            "-m",
            f"tests.conformance.extract.{UNIT}",
            "--out",
            str(tmp_path),
        ],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )
    fresh = tmp_path / UNIT
    names = sorted(p.name for p in GOLDENS.glob("*.jsonl"))
    assert names
    assert sorted(p.name for p in fresh.glob("*.jsonl")) == names
    for name in names:
        assert (fresh / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_parser_chunkings_cover_the_streaming_bar():
    lines = (
        (GOLDENS / "parser_chunkings.jsonl").read_text(encoding="utf-8").splitlines()
    )
    assert len(lines) >= 2000
