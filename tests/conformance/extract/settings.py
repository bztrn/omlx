# SPDX-License-Identifier: Apache-2.0
"""Record settings.json goldens from omlx.settings over the inputs of tests/test_settings.py.

Run from the repository root:

    python -m tests.conformance.extract.settings [--out DIR]

The module is also a pytest plugin. With --settings-capture=PATH it records every
section dict, settings file and inference-auth patch that tests/test_settings.py
feeds to omlx.settings, so the goldens follow the test inputs.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import logging
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_OUT = REPO_ROOT / "tests" / "conformance" / "goldens" / "unit" / "settings"
BASE_TOKEN = "{BASE}"
_TMP_PATTERNS = (
    re.compile(r"/tmp/pytest-of-[^/\"\\]+/pytest-\d+/[^/\"\\]+"),
    re.compile(r"/tmp/tmp[0-9a-z_]{8}"),
)
_SECRET = re.compile(r'"secret_key": "[0-9a-f]{64}"')
_FIXED_SECRET = '"secret_key": "' + "0" * 64 + '"'
_SET_MESSAGE = re.compile(r"\{('[^']*'(?:, '[^']*')*)\}")

SECTION_CLASSES = (
    ("server", "ServerSettings"),
    ("model", "ModelSettings"),
    ("memory", "MemorySettings"),
    ("scheduler", "SchedulerSettings"),
    ("cache", "CacheSettings"),
    ("auth", "AuthSettings"),
    ("mcp", "MCPSettings"),
    ("huggingface", "HuggingFaceSettings"),
    ("modelscope", "ModelScopeSettings"),
    ("network", "NetworkSettings"),
    ("tls", "TLSSettings"),
    ("sampling", "SamplingSettings"),
    ("logging", "LoggingSettings"),
    ("claude_code", "ClaudeCodeSettings"),
    ("integrations", "IntegrationSettings"),
    ("ui", "UISettings"),
    ("usage", "UsageSettings"),
    ("idle_timeout", "ModelIdleTimeoutSettings"),
)

_captured: list[tuple[str, str, str]] = []


def normalize(text: str) -> str:
    """Replace per-run temporary directories and generated secret keys."""
    for pattern in _TMP_PATTERNS:
        text = pattern.sub(BASE_TOKEN, text)
    return _SECRET.sub(_FIXED_SECRET, text)


def pytest_addoption(parser):
    parser.addoption("--settings-capture", default=None)


def pytest_configure(config):
    target = config.getoption("--settings-capture", default=None)
    if not target:
        return
    from omlx import settings as module

    for name, class_name in SECTION_CLASSES:
        cls = getattr(module, class_name)
        original = cls.from_dict.__func__

        def from_dict(klass, data, _original=original, _name=name):
            with contextlib.suppress(TypeError, ValueError):
                _captured.append(("section", _name, json.dumps(data)))
            return _original(klass, data)

        cls.from_dict = classmethod(from_dict)

    original_load = module.GlobalSettings._load_from_file

    def load_from_file(self, path):
        with contextlib.suppress(OSError, UnicodeDecodeError):
            _captured.append(("file", "", path.read_text(encoding="utf-8")))
        return original_load(self, path)

    module.GlobalSettings._load_from_file = load_from_file

    original_save = module.GlobalSettings._save_data

    def save_data(self, data):
        with contextlib.suppress(TypeError, ValueError):
            _captured.append(("file", "", json.dumps(data, indent=2)))
        return original_save(self, data)

    module.GlobalSettings._save_data = save_data

    original_validate = module.GlobalSettings.validate

    def validate(self):
        try:
            data = self.to_dict()
            del data["base_path"]
            _captured.append(("file", "", json.dumps(data, indent=2)))
        except (TypeError, ValueError, AttributeError, IndexError):
            pass
        return original_validate(self)

    module.GlobalSettings.validate = validate

    original_ensure = module.GlobalSettings.ensure_inference_auth_setting

    def ensure_inference_auth_setting(self):
        path = self.base_path / "settings.json"
        before = path.read_text(encoding="utf-8") if path.exists() else None
        _captured.append(("auth_patch", "", json.dumps(before)))
        return original_ensure(self)

    module.GlobalSettings.ensure_inference_auth_setting = ensure_inference_auth_setting


def pytest_unconfigure(config):
    target = config.getoption("--settings-capture", default=None)
    if not target:
        return
    with open(target, "w", encoding="utf-8") as handle:
        for kind, section, payload in _captured:
            handle.write(json.dumps([kind, section, payload]) + "\n")


def capture_inputs() -> list[tuple[str, str, str]]:
    """Run tests/test_settings.py with this plugin and return deduplicated inputs."""
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "capture.jsonl"
        env = {k: v for k, v in os.environ.items() if not k.startswith("OMLX_")}
        env["PYTHONHASHSEED"] = "0"
        subprocess.run(
            [
                sys.executable,
                "-m",
                "pytest",
                "-p",
                "no:cacheprovider",
                "-n",
                "0",
                "-q",
                "-p",
                "tests.conformance.extract.settings",
                f"--settings-capture={target}",
                "tests/test_settings.py",
            ],
            cwd=REPO_ROOT,
            env=env,
            check=True,
            stdout=subprocess.DEVNULL,
        )
        rows = [
            json.loads(line) for line in target.read_text(encoding="utf-8").splitlines()
        ]
    seen: set[tuple[str, str, str]] = set()
    inputs = []
    for kind, section, payload in rows:
        key = (kind, section, normalize(payload))
        if key not in seen:
            seen.add(key)
            inputs.append(key)
    return inputs


def _error_name(exc: BaseException) -> str:
    return type(exc).__name__


def _canonical_message(message: str) -> str:
    """Sort the elements of a printed Python set, whose order depends on hashing."""
    return _SET_MESSAGE.sub(
        lambda m: "{" + ", ".join(sorted(m.group(1).split(", "))) + "}", message
    )


def section_case(section: str, payload: str) -> dict:
    from omlx import settings as module

    cls = getattr(module, dict(SECTION_CLASSES)[section])
    case = {"section": section, "input": payload}
    try:
        case["output"] = json.dumps(
            cls.from_dict(json.loads(payload)).to_dict(), indent=2
        )
    except Exception as exc:
        case["error"] = _error_name(exc)
    return case


def _serialized(settings) -> str:
    data = settings.to_dict()
    del data["base_path"]
    return json.dumps(data, indent=2)


def _inside(path: Path, base: Path) -> bool:
    return path == base or base in path.parents


def file_case(text: str) -> dict:
    from omlx.settings import GlobalSettings

    case: dict = {"input": text}
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "settings.json"
        source.write_text(text, encoding="utf-8")
        settings = GlobalSettings(base_path=Path("/nonexistent-omlx-base"))
        try:
            settings._load_from_file(source)
        except Exception as exc:
            case["load_error"] = _error_name(exc)
            return case
        case["corrupt"] = not source.exists()
    try:
        case["output"] = _serialized(settings)
    except Exception as exc:
        case["output_error"] = _error_name(exc)
    try:
        case["errors"] = [_canonical_message(m) for m in settings.validate()]
    except Exception as exc:
        case["validate_error"] = _error_name(exc)
    case["saved"] = saved_output(text)
    return case


def saved_output(text: str) -> str | None:
    """Return what GlobalSettings.save() writes after loading text, or None."""
    from omlx.settings import GlobalSettings

    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        try:
            json.loads(text)
        except ValueError:
            return None
        (base / "settings.json").write_text(
            text.replace(BASE_TOKEN, str(base)), encoding="utf-8"
        )
        try:
            settings = GlobalSettings.load(base_path=base)
            touched = [
                settings.logging.get_log_dir(base),
                settings.cache.get_ssd_cache_dir(base),
                *settings.model.get_model_dirs(base),
            ]
        except Exception:
            return None
        if not all(_inside(path, base) for path in touched):
            return None
        try:
            settings.save()
        except Exception:
            return None
        return (
            (base / "settings.json")
            .read_text(encoding="utf-8")
            .replace(str(base), BASE_TOKEN)
        )


def patch_case(op: str, before: str | None) -> dict:
    from omlx.settings import GlobalSettings

    case: dict = {"op": op, "before": before}
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        if before is not None:
            (base / "settings.json").write_text(before, encoding="utf-8")
        settings = GlobalSettings(base_path=base)
        try:
            if op == "ensure_inference_auth_setting":
                settings.ensure_inference_auth_setting()
            else:
                settings.save_setting(
                    "integrations", "latest_transformers_enabled", False
                )
            path = base / "settings.json"
            case["after"] = path.read_text(encoding="utf-8") if path.exists() else None
        except Exception as exc:
            case["error"] = _error_name(exc)
    return case


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, sort_keys=True, ensure_ascii=False) + "\n")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args(argv)
    disabled = logging.root.manager.disable
    removed = {k: v for k, v in os.environ.items() if k.startswith("OMLX_")}
    logging.disable(logging.CRITICAL)
    for name in removed:
        del os.environ[name]
    try:
        inputs = capture_inputs()
        sections = [section_case(s, p) for kind, s, p in inputs if kind == "section"]
        files = [file_case(p) for kind, _, p in inputs if kind == "file"]
        befores = [json.loads(p) for kind, _, p in inputs if kind == "auth_patch"]
        patches = [patch_case("ensure_inference_auth_setting", b) for b in befores]
        patches += [patch_case("save_setting", b) for b in befores]
        write_jsonl(args.out / "sections.jsonl", sections)
        write_jsonl(args.out / "files.jsonl", files)
        write_jsonl(args.out / "patches.jsonl", patches)
        return 0
    finally:
        os.environ.update(removed)
        logging.disable(disabled)


if __name__ == "__main__":
    sys.exit(main())
