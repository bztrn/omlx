# SPDX-License-Identifier: Apache-2.0
"""The committed web_shells goldens are what the extractor produces today."""

import subprocess
import sys
from pathlib import Path

from omlx_web import routes

ROOT = Path(__file__).resolve().parents[2]
GOLDENS = Path(__file__).parent / "goldens" / "unit" / "web_shells"


def _run_extractor(out: Path) -> None:
    subprocess.run(
        [
            sys.executable,
            "-m",
            "tests.conformance.extract.web_shells",
            "--out",
            str(out),
        ],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    _run_extractor(tmp_path)
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_extractor_leaves_the_web_app_untouched(tmp_path: Path) -> None:
    host = routes._host
    static = routes.templates.env.globals["static"]
    _run_extractor(tmp_path)
    assert routes._host is host
    assert routes.templates.env.globals["static"] is static
