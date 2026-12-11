# Control-Plane Slices Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Port three control-plane slices to Rust with byte-level parity against the Python reference: `settings.json` load/validate/save (`omlx-config`), itsdangerous-compatible admin session tokens and API key checks (`omlx-auth`), and the admin web shells rendered with minijinja (`omlx-web`). Exit criteria E4, E5 and E6 of the design spec.

**Architecture:** Each slice gets a Python extractor under `tests/conformance/extract/` that drives the real Python code and writes deterministic JSONL goldens under `tests/conformance/goldens/unit/<unit>/`, a pytest that re-runs the extractor and asserts byte-identical output, and a Rust crate whose integration tests replay the goldens. `omlx-config` keeps a Python-shaped JSON value (`pyjson::Value`, insertion-ordered, int/float distinct) so `json.dump(indent=2)` output, `repr` of floats and Python error messages are reproduced exactly. `omlx-auth` reimplements `URLSafeTimedSerializer` (SHA-1 key derivation, HMAC-SHA1, lenient base64). `omlx-web` renders the jinja2 templates with minijinja plus a markupsafe formatter and Python-compatible `tojson`. Routes stay Python-owned (design R9); the crates are libraries.

**Tech Stack:** Rust 1.97 (edition 2024, rust-version 1.90), minijinja 3.1.0, hmac 0.13.0, sha1 0.11.0, sha2 0.11.3, base64 0.23.1, subtle 2.6.1, serde_json 1.0.157 (preserve_order), indexmap 2.14.2, tempfile 3.27.0, thiserror; Python 3.12.3 reference env with pytest 9.1.1, itsdangerous 2.2.0, jinja2 via Starlette `Jinja2Templates`.

**Spec:** `docs/superpowers/specs/2026-12-10-native-rewrite-design.md` (sections 8, 10, 10.1, 11; exit criteria E4, E5, E6; requirement R9).

## Global Constraints

Repository and machine rules (from `.superpowers/tracks.md`), binding on every task:

- Machine: Linux x86_64, 4 cores. Rust 1.97, edition 2024; the workspace declares `rust-version = "1.90"`.
- Python reference env: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate` (Python 3.12.3, Unicode 15.0). `omlx` is not installed in it: run Python from the worktree root so `import omlx` resolves to the worktree.
- Pytest: from the worktree root, `python -m pytest -p no:cacheprovider -n 0 <files>`.
- Cargo: from `<worktree>/native`, always with `CARGO_BUILD_JOBS=2` (other agents build at the same time). Commands below are written as `cd native && CARGO_BUILD_JOBS=2 cargo ...`.
- huggingface.co is blocked; never download a model. Do not probe other hosts. Use Context7 for crate APIs; versions are pinned in `native/Cargo.toml`.
- Apache-2.0 SPDX header (`// SPDX-License-Identifier: Apache-2.0` or `# SPDX-License-Identifier: Apache-2.0`) on every new source file.
- No TODO or FIXME, no commented-out code, no debug prints. Comments only for non-obvious invariants, one or two lines, ASCII punctuation. Doc comments only on public items.
- Tests assert exact observable values. No sleep-based waits.
- Do not skip, loosen or delete Python tests. Do not reformat lines you did not change.
- No `OMLX_*` environment variable that switches behaviour.
- Port behaviour; write original code.
- `cargo fmt` clean and `cargo clippy --all-targets -- -D warnings` clean for every crate you touch.
- No `unwrap()` or `expect()` outside tests and `main`. No `unsafe`.
- New dependencies only from `[workspace.dependencies]`. This plan adds exactly one crate-level line: `sha2.workspace = true` under `[dev-dependencies]` of `omlx-web` (Task 9). Nothing is added to the root manifest.
- Goldens: extractor `tests/conformance/extract/<unit>.py` writes deterministic JSONL to `tests/conformance/goldens/unit/<unit>/`; `tests/conformance/test_extract_<unit>.py` re-runs it into a temp dir and asserts byte-identical output. Rust reads goldens via `concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/conformance/goldens/...")`.

Owned paths (touch nothing else; `.superpowers/` is git-excluded scratch for this track):

- `native/crates/omlx-config/**`, `native/crates/omlx-auth/**`, `native/crates/omlx-web/**`
- `tests/conformance/extract/{settings,session_tokens,web_shells}.py`
- `tests/conformance/test_extract_{settings,session_tokens,web_shells}.py`
- `tests/conformance/goldens/unit/{settings,session_tokens,web_shells}/**`
- Workspace for notes and the exit results: `.superpowers/sdd/control-plane/`

`native/Cargo.lock`: the committed lock at `5e83f23` is stale (its `omlx-conform` entry lists `omlx-auth`, `omlx-config`, `omlx-parse`, `omlx-web`, which that manifest does not declare; `cargo metadata --offline --locked` exits 101 "cannot update the lock file"). The first cargo command rewrites it. Never `git add native/Cargo.lock`; Task 10 reports its state.

Existing state at the base commit: each of the three crates has only `Cargo.toml` and `src/lib.rs` (SPDX line plus a doc comment). Manifests already declare: `omlx-config` deps indexmap, serde, serde_json, thiserror, libc, tempfile, dev-dep similar; `omlx-auth` deps base64, hmac, sha1, sha2, subtle, serde, serde_json, thiserror; `omlx-web` deps minijinja, serde, serde_json, thiserror, indexmap, dev-dep similar. `tests/conformance/__init__.py` exists; `tests/conformance/extract/` does not and works as an implicit namespace package (`python -m tests.conformance.extract.<unit>` runs).

Commit trailer for every commit in this plan (append after a blank line):

```
Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa
```

## Review Focus

The five failure modes most likely to slip past the golden replays, each with a dedicated test in the task that owns the code:

1. **Torn or world-readable `settings.json`.** The goldens compare text only. `save` must write `settings.json.<pid>.tmp` with mode 0600, rename it over the target, and remove the temp file when any step fails. Test: `native/crates/omlx-config/tests/store.rs` `save_writes_mode_0600_and_leaves_no_temp_file` and `failed_write_removes_temp_file_and_keeps_old_document` (Task 5).
2. **Corrupt file handling.** A non-JSON `settings.json` must be renamed to `settings.json.corrupt-YYYYmmdd-HHMMSS` (UTC here; Python uses local time) with its bytes intact, and defaults used. Test: `store.rs` `corrupt_file_is_renamed_and_defaults_are_used` and `quarantine_names_use_utc_calendar` (Task 5).
3. **Timestamp arithmetic in session tokens.** A 9-byte timestamp must be `BadSignature`, not a shift overflow; a token from the future (age < 0) and a `u64::MAX` timestamp must be `Expired`, never accepted and never panic. Test: `native/crates/omlx-auth/tests/session_edges.rs` (Task 7).
4. **Path traversal through the UI language or template names.** `language` comes from settings; `../x`, `de/../de`, `/etc/passwd` and unknown codes must resolve to English exactly like Python's fallback, never read outside `i18n/`. Test: `native/crates/omlx-web/tests/locale_paths.rs` (Task 9).
5. **Float and JSON edge formatting.** `repr(float)` boundaries (`1e+16`, `1e-05`, `5e-324`, `-0.0`, `inf`) and `json.dump` of `NaN`/`-Infinity`/empty containers decide byte parity but are rare in the goldens; lone surrogates must be rejected, `1e400` must parse as `inf`. Test: `native/crates/omlx-config/tests/edge_floats.rs` (Task 2).

---

### Task 1: settings goldens extractor

**Model:** sonnet
**Chain:** config
**Depends on:** none

**Files:**
- Create: `tests/conformance/extract/settings.py`
- Create: `tests/conformance/test_extract_settings.py`
- Create (generated): `tests/conformance/goldens/unit/settings/sections.jsonl`, `files.jsonl`, `patches.jsonl`

**Interfaces:**
- Consumes: `omlx.settings` (`GlobalSettings`, every `*Settings.from_dict`, `_load_from_file`, `_save_data`, `validate`, `ensure_inference_auth_setting`, `save_setting`), `tests/test_settings.py` (inputs; run unchanged in a subprocess).
- Produces: `settings.main(argv: list[str] | None = None) -> int`; CLI `python -m tests.conformance.extract.settings [--out DIR]`; pytest plugin `-p tests.conformance.extract.settings --settings-capture=PATH`. Goldens:
  - `sections.jsonl`: 135 rows `{"section", "input", "output"}` or `{"section", "input", "error"}`; `input` is compact JSON text, `output` is `json.dumps(section.to_dict(), indent=2)`.
  - `files.jsonl`: 128 rows `{"input", "corrupt", "output", "errors", "saved"}`; `output` is the indent=2 document `save()` would write before `ensure_directories`, `errors` is `validate()` (the two set-valued messages sorted), `saved` is the file `load()` + `save()` writes in a temp base with the base path replaced by `{BASE}` (null in 3 rows whose dirs leave the base). 2 rows are corrupt, 54 have non-empty `errors`, 125 have `saved`.
  - `patches.jsonl`: 6 rows `{"op", "before", "after"}` for `ensure_inference_auth_setting` and `save_setting("integrations", "latest_transformers_enabled", False)` over 3 `before` texts (one is null: no file).

Paths matching `/tmp/pytest-of-[^/"\\]+/pytest-\d+/[^/"\\]+` and `/tmp/tmp[0-9a-z_]{8}` become `{BASE}`; `"secret_key": "<64 hex>"` becomes 64 zeros. Rows are deduplicated in first-seen order and written with `json.dumps(row, sort_keys=True, ensure_ascii=False)`.

- [ ] **Step 1: Write the failing golden test**

Create `tests/conformance/test_extract_settings.py`:

```python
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
```

- [ ] **Step 2: Run it and see it fail**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_settings.py`
Expected: `1 error`, with `E   ImportError: cannot import name 'settings' from 'tests.conformance.extract' (unknown location)`.

- [ ] **Step 3: Write the extractor**

Create `tests/conformance/extract/settings.py` (do not create `tests/conformance/extract/__init__.py`):

```python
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
            try:
                _captured.append(("section", _name, json.dumps(data)))
            except (TypeError, ValueError):
                pass
            return _original(klass, data)

        cls.from_dict = classmethod(from_dict)

    original_load = module.GlobalSettings._load_from_file

    def load_from_file(self, path):
        try:
            _captured.append(("file", "", path.read_text(encoding="utf-8")))
        except (OSError, UnicodeDecodeError):
            pass
        return original_load(self, path)

    module.GlobalSettings._load_from_file = load_from_file

    original_save = module.GlobalSettings._save_data

    def save_data(self, data):
        try:
            _captured.append(("file", "", json.dumps(data, indent=2)))
        except (TypeError, ValueError):
            pass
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
                sys.executable, "-m", "pytest", "-p", "no:cacheprovider", "-n", "0", "-q",
                "-p", "tests.conformance.extract.settings",
                f"--settings-capture={target}", "tests/test_settings.py",
            ],
            cwd=REPO_ROOT, env=env, check=True, stdout=subprocess.DEVNULL,
        )
        rows = [json.loads(line) for line in target.read_text(encoding="utf-8").splitlines()]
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
        case["output"] = json.dumps(cls.from_dict(json.loads(payload)).to_dict(), indent=2)
    except Exception as exc:  # noqa: BLE001 - the error class is the recorded result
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
        except Exception as exc:  # noqa: BLE001
            case["load_error"] = _error_name(exc)
            return case
        case["corrupt"] = not source.exists()
    try:
        case["output"] = _serialized(settings)
    except Exception as exc:  # noqa: BLE001
        case["output_error"] = _error_name(exc)
    try:
        case["errors"] = [_canonical_message(m) for m in settings.validate()]
    except Exception as exc:  # noqa: BLE001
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
        (base / "settings.json").write_text(text.replace(BASE_TOKEN, str(base)), encoding="utf-8")
        try:
            settings = GlobalSettings.load(base_path=base)
            touched = [
                settings.logging.get_log_dir(base),
                settings.cache.get_ssd_cache_dir(base),
                *settings.model.get_model_dirs(base),
            ]
        except Exception:  # noqa: BLE001
            return None
        if not all(_inside(path, base) for path in touched):
            return None
        try:
            settings.save()
        except Exception:  # noqa: BLE001
            return None
        return (base / "settings.json").read_text(encoding="utf-8").replace(str(base), BASE_TOKEN)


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
                settings.save_setting("integrations", "latest_transformers_enabled", False)
            path = base / "settings.json"
            case["after"] = path.read_text(encoding="utf-8") if path.exists() else None
        except Exception as exc:  # noqa: BLE001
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
    logging.disable(logging.CRITICAL)
    for name in [k for k in os.environ if k.startswith("OMLX_")]:
        del os.environ[name]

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


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 4: Generate the goldens and check their shape**

Run: `python -m tests.conformance.extract.settings && wc -l tests/conformance/goldens/unit/settings/*.jsonl`
Expected (about 9 s):
```
   128 tests/conformance/goldens/unit/settings/files.jsonl
     6 tests/conformance/goldens/unit/settings/patches.jsonl
   135 tests/conformance/goldens/unit/settings/sections.jsonl
   269 total
```
Run: `python -m tests.conformance.extract.settings --out /tmp/claude-0/s/147748966392/scratchpad/c-settings-2 && diff -r /tmp/claude-0/s/147748966392/scratchpad/c-settings-2 tests/conformance/goldens/unit/settings && echo SAME`
Expected: `SAME`. Reference digests from the planning run (`sha256sum ... | cut -c1-16`): files `f8fbcaa517ec348f`, patches `abd61df49d4bb1be`, sections `3ed7de8b65557dd1`. If they differ, check that no golden contains a path outside `{BASE}` (`grep -c '/home/\|/root/' tests/conformance/goldens/unit/settings/*.jsonl` must print 0 for each file) and that `tests/test_settings.py` is unchanged from `5e83f23`.

- [ ] **Step 5: Run the golden test and the source suite**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_settings.py tests/test_settings.py`
Expected: `353 passed` (352 in `tests/test_settings.py` plus 1). One `PydanticDeprecatedSince20` warning from `omlx/api/openai_models.py` is pre-existing.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/extract/settings.py tests/conformance/test_extract_settings.py tests/conformance/goldens/unit/settings
git commit -m "test(conformance): settings.json goldens from tests/test_settings.py inputs" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 2: omlx-config Python-shaped JSON and conversions

**Model:** sonnet
**Chain:** config
**Depends on:** 1

**Files:**
- Create: `native/crates/omlx-config/src/error.rs`, `native/crates/omlx-config/src/pyjson.rs`, `native/crates/omlx-config/src/pyconv.rs`
- Modify: `native/crates/omlx-config/src/lib.rs`
- Test: `native/crates/omlx-config/tests/edge_floats.rs`, `native/crates/omlx-config/tests/pyjson_round_trip.rs`

**Interfaces:**
- Consumes: `tests/conformance/goldens/unit/settings/files.jsonl` (Task 1).
- Produces:
  - `pub enum ConfigError { Json { message: String, offset: usize }, Value { context: String, message: String }, Io { path: PathBuf, source: std::io::Error } }` with `pub fn value(context: impl Into<String>, message: impl Into<String>) -> Self` and `pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self`.
  - `pyjson`: `pub type Map = IndexMap<String, Value>`; `pub enum Value { Null, Bool(bool), Int(i128), Float(f64), Str(String), List(Vec<Value>), Dict(Map) }` (derives `Debug, Clone, PartialEq`); `pub fn parse(text: &str) -> Result<Value, ConfigError>` (Python `json.loads`: accepts `NaN`, `Infinity`, `-Infinity`; overflowing floats become `inf`; rejects lone surrogates and integers beyond i128; max depth 512); `pub fn float_repr(x: f64) -> String` (Python `repr`); `pub fn dumps_indent2(value: &Value) -> String` (`json.dumps(indent=2)`, ensure_ascii, no trailing newline); `Value::{truthy, py_repr, py_str, as_str, as_dict, type_name}`.
  - `pyconv`: `pub fn parse_py_float(text: &str) -> Option<f64>`, `pub fn parse_py_int(text: &str) -> Option<i128>`, `pub fn py_float(value: &Value) -> Result<f64, String>`, `pub fn py_int(value: &Value) -> Result<i128, String>`, `pub fn parse_size(value: &Value) -> Result<i128, String>` (`omlx.config.parse_size`; error text `Invalid size string: {S}` or `'<type>' object has no attribute 'strip'`).

`float_repr` must round ties to even: format with `{:e}` to learn the shortest digit count n, then re-format with `{:.(n-1)e}`; this matched Python on 300,000 random floats. The parser and dumper matched Python on 20,013 of 20,014 fuzz documents (the one difference is the lone surrogate `"\ud800"`, rejected here).

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-config/tests/edge_floats.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value, float_repr};

#[test]
fn float_repr_matches_python_on_edges() {
    let cases = [
        (1e16, "1e+16"),
        (1e-5, "1e-05"),
        (5e-324, "5e-324"),
        (0.1 + 0.2, "0.30000000000000004"),
        (-0.0, "-0.0"),
        (f64::MAX, "1.7976931348623157e+308"),
        (123456789012345680.0, "1.2345678901234568e+17"),
        (0.0001, "0.0001"),
        (1e22, "1e+22"),
        (2.5, "2.5"),
        (f64::INFINITY, "inf"),
    ];
    for (x, want) in cases {
        assert_eq!(float_repr(x), want);
    }
}

#[test]
fn dumps_indent2_writes_python_specials_and_empty_containers() {
    let doc = pyjson::parse(r#"{"a": [1.0, NaN, -Infinity], "b": {}, "c": []}"#).unwrap();
    assert_eq!(
        pyjson::dumps_indent2(&doc),
        "{\n  \"a\": [\n    1.0,\n    NaN,\n    -Infinity\n  ],\n  \"b\": {},\n  \"c\": []\n}"
    );
    assert!(pyjson::parse("[\"\\ud800\"]").is_err());
    assert_eq!(pyjson::parse("1e400").unwrap(), Value::Float(f64::INFINITY));
}
```

Create `native/crates/omlx-config/tests/pyjson_round_trip.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};

const FILES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings/files.jsonl"
);

#[test]
fn python_indent2_documents_round_trip() {
    let text = std::fs::read_to_string(FILES).unwrap();
    let mut documents = 0;
    for line in text.lines() {
        let Value::Dict(case) = pyjson::parse(line).unwrap() else {
            panic!("row is not an object")
        };
        for key in ["output", "saved"] {
            if let Some(Value::Str(doc)) = case.get(key) {
                assert_eq!(&pyjson::dumps_indent2(&pyjson::parse(doc).unwrap()), doc);
                documents += 1;
            }
        }
    }
    assert_eq!(documents, 128 + 125);
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test edge_floats --test pyjson_round_trip`
Expected: compile failure `error[E0432]: unresolved import `omlx_config::pyjson``.

- [ ] **Step 3: Implement**

Create `native/crates/omlx-config/src/error.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use std::path::PathBuf;

/// Errors raised while reading, validating or writing `settings.json`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The text is not JSON as Python's `json.loads` accepts it.
    #[error("invalid JSON at byte {offset}: {message}")]
    Json { message: String, offset: usize },
    /// A value has a type or content for which `omlx/settings.py` raises.
    #[error("{context}: {message}")]
    Value { context: String, message: String },
    /// A file system operation failed.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl ConfigError {
    /// A `Value` error.
    pub fn value(context: impl Into<String>, message: impl Into<String>) -> Self {
        ConfigError::Value {
            context: context.into(),
            message: message.into(),
        }
    }

    /// An `Io` error for `path`.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        ConfigError::Io {
            path: path.into(),
            source,
        }
    }
}
```

Create `native/crates/omlx-config/src/pyjson.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! JSON values with the semantics of Python's `json` module.
//!
//! `parse` accepts what `json.loads` accepts (NaN, Infinity, integers of any
//! size up to `i128`, duplicate keys where the last value wins at the first
//! position) and `dumps_indent2` writes what `json.dumps(value, indent=2)`
//! writes, including ASCII escaping and Python float formatting.

use std::fmt::Write as _;

use indexmap::IndexMap;

use crate::error::ConfigError;

/// A JSON object with insertion order preserved, like a Python dict.
pub type Map = IndexMap<String, Value>;

/// A JSON value as Python's `json` module produces it.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Dict(Map),
}

const MAX_DEPTH: usize = 512;

/// Parses `text` with the grammar of `json.loads`.
pub fn parse(text: &str) -> Result<Value, ConfigError> {
    let mut parser = Parser {
        src: text,
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
    };
    parser.skip_ws();
    let value = parser.value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(parser.error("Extra data"));
    }
    Ok(value)
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn error(&self, message: &str) -> ConfigError {
        ConfigError::Json {
            message: message.to_string(),
            offset: self.pos,
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn literal(&mut self, word: &str) -> bool {
        if self.src[self.pos..].starts_with(word) {
            self.pos += word.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Result<Value, ConfigError> {
        match self.bytes.get(self.pos) {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => {
                self.pos += 1;
                self.string().map(Value::Str)
            }
            Some(b'n') if self.literal("null") => Ok(Value::Null),
            Some(b't') if self.literal("true") => Ok(Value::Bool(true)),
            Some(b'f') if self.literal("false") => Ok(Value::Bool(false)),
            Some(b'N') if self.literal("NaN") => Ok(Value::Float(f64::NAN)),
            Some(b'I') if self.literal("Infinity") => Ok(Value::Float(f64::INFINITY)),
            Some(b'-') if self.literal("-Infinity") => Ok(Value::Float(f64::NEG_INFINITY)),
            Some(c) if *c == b'-' || c.is_ascii_digit() => self.number(),
            _ => Err(self.error("Expecting value")),
        }
    }

    fn digits(&mut self) {
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
    }

    fn number(&mut self) -> Result<Value, ConfigError> {
        let start = self.pos;
        if self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(c) if c.is_ascii_digit() => self.digits(),
            _ => {
                self.pos = start;
                return Err(self.error("Expecting value"));
            }
        }
        let mut is_float = false;
        if self.bytes.get(self.pos) == Some(&b'.')
            && self.bytes.get(self.pos + 1).is_some_and(u8::is_ascii_digit)
        {
            is_float = true;
            self.pos += 1;
            self.digits();
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            let mut end = self.pos + 1;
            if matches!(self.bytes.get(end), Some(b'+' | b'-')) {
                end += 1;
            }
            if self.bytes.get(end).is_some_and(u8::is_ascii_digit) {
                self.pos = end;
                self.digits();
                is_float = true;
            }
        }
        let text = &self.src[start..self.pos];
        if is_float {
            text.parse::<f64>()
                .map(Value::Float)
                .map_err(|_| self.error("Invalid number"))
        } else {
            text.parse::<i128>()
                .map(Value::Int)
                .map_err(|_| self.error("Integer out of range"))
        }
    }

    fn hex4(&mut self) -> Result<u32, ConfigError> {
        let digits = self
            .src
            .get(self.pos..self.pos + 4)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| self.error("Invalid \\uXXXX escape"))?;
        self.pos += 4;
        u32::from_str_radix(digits, 16).map_err(|_| self.error("Invalid \\uXXXX escape"))
    }

    fn string(&mut self) -> Result<String, ConfigError> {
        let mut out = String::new();
        loop {
            let start = self.pos;
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|b| *b != b'"' && *b != b'\\' && *b >= 0x20)
            {
                self.pos += 1;
            }
            out.push_str(&self.src[start..self.pos]);
            match self.bytes.get(self.pos) {
                None => return Err(self.error("Unterminated string")),
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let escape = *self
                        .bytes
                        .get(self.pos)
                        .ok_or_else(|| self.error("Unterminated string"))?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xd800..0xdc00).contains(&code)
                                && self.src[self.pos..].starts_with("\\u")
                            {
                                let resume = self.pos;
                                self.pos += 2;
                                let low = self.hex4()?;
                                if (0xdc00..0xe000).contains(&low) {
                                    code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                                } else {
                                    self.pos = resume;
                                }
                            }
                            out.push(
                                char::from_u32(code).ok_or_else(|| self.error("Lone surrogate"))?,
                            );
                        }
                        _ => {
                            self.pos -= 1;
                            return Err(self.error("Invalid \\escape"));
                        }
                    }
                }
                Some(_) => return Err(self.error("Invalid control character")),
            }
        }
    }

    fn enter(&mut self) -> Result<(), ConfigError> {
        self.pos += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("Nesting too deep"));
        }
        self.skip_ws();
        Ok(())
    }

    fn array(&mut self) -> Result<Value, ConfigError> {
        self.enter()?;
        let mut items = Vec::new();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::List(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(Value::List(items));
                }
                _ => return Err(self.error("Expecting ',' delimiter")),
            }
        }
    }

    fn object(&mut self) -> Result<Value, ConfigError> {
        self.enter()?;
        let mut map = Map::new();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::Dict(map));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err(self.error("Expecting property name enclosed in double quotes"));
            }
            self.pos += 1;
            let key = self.string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(self.error("Expecting ':' delimiter"));
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(Value::Dict(map));
                }
                _ => return Err(self.error("Expecting ',' delimiter")),
            }
        }
    }
}

/// Formats a float like Python's `repr(float)` (`nan`, `inf`, `1e+16`, `0.0001`).
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    // `{:e}` gives the shortest round-trip digit count but rounds ties up;
    // re-rounding to that many digits gives the nearest, ties-to-even, as Python.
    let shortest = format!("{x:e}");
    let digit_count = shortest
        .split('e')
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_digit)
        .count();
    let exact = format!("{:.*e}", digit_count.saturating_sub(1), x);
    let (mantissa, exponent) = exact.split_once('e').unwrap_or((exact.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let mut out = String::new();
    if x < 0.0 {
        out.push('-');
    }
    if (-4..16).contains(&exponent) {
        if exponent >= 0 {
            let point = exponent as usize + 1;
            if digits.len() > point {
                out.push_str(&digits[..point]);
                out.push('.');
                out.push_str(&digits[point..]);
            } else {
                out.push_str(&digits);
                out.extend(std::iter::repeat_n('0', point - digits.len()));
                out.push_str(".0");
            }
        } else {
            out.push_str("0.");
            out.extend(std::iter::repeat_n('0', (-exponent - 1) as usize));
            out.push_str(&digits);
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let sign = if exponent < 0 { '-' } else { '+' };
        let _ = write!(out, "e{sign}{:02}", exponent.abs());
    }
    out
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

/// Serializes like `json.dumps(value, indent=2)` with Python's defaults.
pub fn dumps_indent2(value: &Value) -> String {
    let mut out = String::new();
    write_indented(value, 0, &mut out);
    out
}

fn newline_indent(level: usize, out: &mut String) {
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', level * 2));
}

fn write_indented(value: &Value, level: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::Float(f) if f.is_nan() => out.push_str("NaN"),
        Value::Float(f) if f.is_infinite() => {
            out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
        }
        Value::Float(f) => out.push_str(&float_repr(*f)),
        Value::Str(s) => write_json_string(s, out),
        Value::List(items) if items.is_empty() => out.push_str("[]"),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline_indent(level + 1, out);
                write_indented(item, level + 1, out);
            }
            newline_indent(level, out);
            out.push(']');
        }
        Value::Dict(map) if map.is_empty() => out.push_str("{}"),
        Value::Dict(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline_indent(level + 1, out);
                write_json_string(key, out);
                out.push_str(": ");
                write_indented(item, level + 1, out);
            }
            newline_indent(level, out);
            out.push('}');
        }
    }
}

fn write_py_str_repr(s: &str, out: &mut String) {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
}

impl Value {
    /// Python truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(items) => !items.is_empty(),
            Value::Dict(map) => !map.is_empty(),
        }
    }

    /// Python `repr()` of the value.
    pub fn py_repr(&self) -> String {
        let mut out = String::new();
        self.write_repr(&mut out);
        out
    }

    fn write_repr(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("None"),
            Value::Bool(b) => out.push_str(if *b { "True" } else { "False" }),
            Value::Int(i) => {
                let _ = write!(out, "{i}");
            }
            Value::Float(f) => out.push_str(&float_repr(*f)),
            Value::Str(s) => write_py_str_repr(s, out),
            Value::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_repr(out);
                }
                out.push(']');
            }
            Value::Dict(map) => {
                out.push('{');
                for (i, (key, item)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_py_str_repr(key, out);
                    out.push_str(": ");
                    item.write_repr(out);
                }
                out.push('}');
            }
        }
    }

    /// Python `str()` of the value.
    pub fn py_str(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// Returns the string when the value is a `str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Returns the map when the value is a `dict`.
    pub fn as_dict(&self) -> Option<&Map> {
        match self {
            Value::Dict(map) => Some(map),
            _ => None,
        }
    }

    /// Short name of the Python type, for error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NoneType",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "str",
            Value::List(_) => "list",
            Value::Dict(_) => "dict",
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Value::Int(i128::from(i))
    }
}

impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Value::Float(f)
    }
}
```

Create `native/crates/omlx-config/src/pyconv.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Python conversions (`float()`, `int()`, `parse_size`) on JSON values.

use crate::pyjson::Value;

fn strip_underscores(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'_' {
            let before = i.checked_sub(1).and_then(|j| bytes.get(j));
            let after = bytes.get(i + 1);
            if !before.is_some_and(u8::is_ascii_digit) || !after.is_some_and(u8::is_ascii_digit) {
                return None;
            }
        }
    }
    Some(text.replace('_', ""))
}

/// `float(text)` for a Python `str`; `None` where Python raises ValueError.
pub fn parse_py_float(text: &str) -> Option<f64> {
    strip_underscores(text.trim())?.parse::<f64>().ok()
}

/// `int(text)` for a Python `str`; `None` where Python raises ValueError.
pub fn parse_py_int(text: &str) -> Option<i128> {
    let cleaned = strip_underscores(text.trim())?;
    let digits = cleaned.strip_prefix(['+', '-']).unwrap_or(&cleaned);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    cleaned.parse::<i128>().ok()
}

/// Python `float(value)`; the error is the message Python's exception carries.
pub fn py_float(value: &Value) -> Result<f64, String> {
    match value {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        Value::Str(s) => parse_py_float(s)
            .ok_or_else(|| format!("could not convert string to float: {}", value.py_repr())),
        other => Err(format!(
            "float() argument must be a string or a real number, not '{}'",
            other.type_name()
        )),
    }
}

/// Python `int(value)`; the error is the message Python's exception carries.
pub fn py_int(value: &Value) -> Result<i128, String> {
    match value {
        Value::Bool(b) => Ok(i128::from(*b)),
        Value::Int(i) => Ok(*i),
        Value::Float(f) if f.is_finite() => Ok(f.trunc() as i128),
        Value::Float(f) if f.is_nan() => Err("cannot convert float NaN to integer".into()),
        Value::Float(_) => Err("cannot convert float infinity to integer".into()),
        Value::Str(s) => parse_py_int(s).ok_or_else(|| {
            format!(
                "invalid literal for int() with base 10: {}",
                value.py_repr()
            )
        }),
        other => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            other.type_name()
        )),
    }
}

const SIZE_UNITS: [(&str, f64); 5] = [
    ("B", 1.0),
    ("KB", 1024.0),
    ("MB", 1_048_576.0),
    ("GB", 1_073_741_824.0),
    ("TB", 1_099_511_627_776.0),
];

/// `omlx.config.parse_size`; the error is the message of the exception Python raises.
pub fn parse_size(value: &Value) -> Result<i128, String> {
    let Value::Str(text) = value else {
        return Err(format!(
            "'{}' object has no attribute 'strip'",
            value.type_name()
        ));
    };
    let size = text.trim().to_uppercase();
    for (unit, multiplier) in SIZE_UNITS {
        if let Some(number) = size.strip_suffix(unit)
            && let Some(parsed) = parse_py_float(number)
        {
            let bytes = parsed * multiplier;
            if bytes.is_finite() {
                return Ok(bytes.trunc() as i128);
            }
        }
    }
    parse_py_int(&size).ok_or_else(|| format!("Invalid size string: {size}"))
}
```

Replace `native/crates/omlx-config/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod pyconv;
pub mod pyjson;

pub use error::ConfigError;
```

- [ ] **Step 4: Run the tests and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config`
Expected: `edge_floats` reports `test result: ok. 2 passed`, `pyjson_round_trip` reports `test result: ok. 1 passed` (253 documents: 128 `output` plus 125 `saved`).
Run: `cd native && cargo fmt -p omlx-config --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config --all-targets -- -D warnings`
Expected: no output from fmt; clippy ends with `Finished` and no warnings.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-config
git commit -m "feat(omlx-config): Python-compatible JSON values, float repr and size parsing" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 3: omlx-config sections

**Model:** sonnet
**Chain:** config
**Depends on:** 2

**Files:**
- Create: `native/crates/omlx-config/src/sections.rs`
- Modify: `native/crates/omlx-config/src/lib.rs`
- Test: `native/crates/omlx-config/tests/golden_sections.rs`

**Interfaces:**
- Consumes: `pyjson::{Map, Value, parse, dumps_indent2}`, `pyconv::{py_float, py_int}`, `ConfigError::value` (Task 2); `sections.jsonl` (Task 1).
- Produces: one struct per `settings.json` section, each with `pub fn from_dict(data: &Value) -> Result<Self, ConfigError>` (the dataclass `from_dict`, Python's conversions and error cases) and `pub fn to_dict(&self) -> Value` (`ModelSection::to_dict` returns `Result<Value, ConfigError>`), plus `Default` equal to the dataclass defaults:
  - full structs `ServerSettings`, `ModelSection` (fields `model_dirs, model_dir, model_fallback, hide_helper_models, single_model_mode: Value`), `MemorySettings` (`memory_guard_tier: String`, `memory_guard_custom_ceiling_gb: f64`, `prefill_safe_zone_ratio: f64`, `prefill_min_chunk_tokens: i128`, ...), `SchedulerSettings`, `CacheSettings` (`ssd_cache_dir: Value`, `gdn_ssd_split_enabled: Value`, `fn gdn_snapshot_storage(&self) -> Value`, `fn gdn_ssd_split_effective(&self) -> Value`), `AuthSettings` (`sub_keys: Vec<Map>`);
  - `pub struct RawSection` (`fn get(&self, key: &str) -> &Value`, `fn name(&self) -> &'static str`) and newtypes `McpSettings`, `HuggingFaceSettings`, `ModelScopeSettings`, `NetworkSettings`, `SamplingSettings`, `LoggingSettings`, `UsageSettings`, `ClaudeCodeSettings`, `IdleTimeoutSettings`, `TlsSettings`, `UiSettings`, `IntegrationSettings`, each `pub struct X(pub RawSection)`;
  - `pub const SECTION_NAMES: [&str; 18]` and `pub fn section_round_trip(name: &str, data: &Value) -> Result<Value, ConfigError>`.

- [ ] **Step 1: Write the failing test**

Create `native/crates/omlx-config/tests/golden_sections.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};
use omlx_config::sections::section_round_trip;

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| pyjson::parse(line).unwrap())
        .collect()
}

fn field<'a>(case: &'a Value, key: &str) -> Option<&'a Value> {
    case.as_dict().unwrap().get(key)
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    field(case, key).and_then(Value::as_str).unwrap()
}

#[test]
fn sections_round_trip_like_python() {
    let cases = cases("sections.jsonl");
    assert_eq!(cases.len(), 135);
    for case in &cases {
        let input = pyjson::parse(text(case, "input")).unwrap();
        let got = section_round_trip(text(case, "section"), &input);
        match field(case, "output") {
            Some(Value::Str(want)) => assert_eq!(
                &pyjson::dumps_indent2(&got.unwrap()),
                want,
                "input {}",
                text(case, "input")
            ),
            _ => assert!(got.is_err(), "Python raised for {}", text(case, "input")),
        }
    }
}
```

- [ ] **Step 2: Run it and see it fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test golden_sections`
Expected: compile failure `error[E0432]: unresolved import `omlx_config::sections``.

- [ ] **Step 3: Implement**

Create `native/crates/omlx-config/src/sections.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The sections of `settings.json`, ported from the dataclasses in
//! `omlx/settings.py`. Fields keep the raw JSON value wherever Python keeps
//! the raw value, so a round trip writes back exactly what Python writes.

use crate::error::ConfigError;
use crate::pyconv::{py_float, py_int};
use crate::pyjson::{Map, Value};

fn section<'a>(name: &str, data: &'a Value) -> Result<&'a Map, ConfigError> {
    data.as_dict().ok_or_else(|| {
        ConfigError::value(
            name,
            format!("'{}' object has no attribute 'get'", data.type_name()),
        )
    })
}

fn get(data: &Map, key: &str, default: Value) -> Value {
    data.get(key).cloned().unwrap_or(default)
}

fn get_null(data: &Map, key: &str) -> Value {
    get(data, key, Value::Null)
}

fn float_of(name: &str, key: &str, value: &Value) -> Result<f64, ConfigError> {
    py_float(value).map_err(|m| ConfigError::value(format!("{name}.{key}"), m))
}

fn str_value(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn dict<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Dict(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/// `ServerSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSettings {
    pub host: String,
    pub port: Value,
    pub log_level: Value,
    pub cors_origins: Value,
    pub server_aliases: Value,
    pub sse_keepalive_mode: Value,
    pub auto_start_on_launch: Value,
    pub burst_decode_mode: Value,
    pub preserve_mid_system_cache: Value,
    pub distributed_inference_enabled: Value,
    pub max_audio_upload_size: Value,
    pub max_image_upload_size: Value,
    pub max_request_body_size: Value,
    pub max_image_side_length: Value,
    pub gpu_keep_warm_interval: f64,
    pub gpu_keep_warm_idle_window: f64,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: Value::Int(8000),
            log_level: str_value("info"),
            cors_origins: Value::List(vec![str_value("*")]),
            server_aliases: Value::List(vec![]),
            sse_keepalive_mode: str_value("chunk"),
            auto_start_on_launch: Value::Bool(true),
            burst_decode_mode: str_value("balanced"),
            preserve_mid_system_cache: Value::Bool(true),
            distributed_inference_enabled: Value::Bool(false),
            max_audio_upload_size: str_value("100MB"),
            max_image_upload_size: str_value("50MB"),
            max_request_body_size: str_value("512MB"),
            max_image_side_length: Value::Int(2048),
            gpu_keep_warm_interval: 0.5,
            gpu_keep_warm_idle_window: 300.0,
        }
    }
}

impl ServerSettings {
    /// `ServerSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("server", data)?;
        let host = match d.get("host").or_else(|| d.get("bind_address")) {
            None => "127.0.0.1".to_string(),
            Some(Value::List(items)) => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    let Value::Str(s) = item else {
                        return Err(ConfigError::value(
                            "server.host",
                            format!(
                                "sequence item {}: expected str instance, {} found",
                                parts.len(),
                                item.type_name()
                            ),
                        ));
                    };
                    parts.push(s.as_str());
                }
                parts.join(", ")
            }
            Some(other) => other.py_str(),
        };
        Ok(Self {
            host,
            port: get(d, "port", Value::Int(8000)),
            log_level: get(d, "log_level", str_value("info")),
            cors_origins: get(d, "cors_origins", Value::List(vec![str_value("*")])),
            server_aliases: get(d, "server_aliases", Value::List(vec![])),
            sse_keepalive_mode: get(d, "sse_keepalive_mode", str_value("chunk")),
            auto_start_on_launch: get(d, "auto_start_on_launch", Value::Bool(true)),
            burst_decode_mode: get(d, "burst_decode_mode", str_value("balanced")),
            preserve_mid_system_cache: get(d, "preserve_mid_system_cache", Value::Bool(true)),
            distributed_inference_enabled: get(
                d,
                "distributed_inference_enabled",
                Value::Bool(false),
            ),
            max_audio_upload_size: get(d, "max_audio_upload_size", str_value("100MB")),
            max_image_upload_size: get(d, "max_image_upload_size", str_value("50MB")),
            max_request_body_size: get(d, "max_request_body_size", str_value("512MB")),
            max_image_side_length: get(d, "max_image_side_length", Value::Int(2048)),
            gpu_keep_warm_interval: float_of(
                "server",
                "gpu_keep_warm_interval",
                &get(d, "gpu_keep_warm_interval", Value::Float(0.5)),
            )?,
            gpu_keep_warm_idle_window: float_of(
                "server",
                "gpu_keep_warm_idle_window",
                &get(d, "gpu_keep_warm_idle_window", Value::Float(300.0)),
            )?,
        })
    }

    /// `ServerSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("host", Value::Str(self.host.clone())),
            ("port", self.port.clone()),
            ("log_level", self.log_level.clone()),
            ("cors_origins", self.cors_origins.clone()),
            ("server_aliases", self.server_aliases.clone()),
            ("sse_keepalive_mode", self.sse_keepalive_mode.clone()),
            ("auto_start_on_launch", self.auto_start_on_launch.clone()),
            ("burst_decode_mode", self.burst_decode_mode.clone()),
            (
                "preserve_mid_system_cache",
                self.preserve_mid_system_cache.clone(),
            ),
            (
                "distributed_inference_enabled",
                self.distributed_inference_enabled.clone(),
            ),
            ("max_audio_upload_size", self.max_audio_upload_size.clone()),
            ("max_image_upload_size", self.max_image_upload_size.clone()),
            ("max_request_body_size", self.max_request_body_size.clone()),
            ("max_image_side_length", self.max_image_side_length.clone()),
            (
                "gpu_keep_warm_interval",
                Value::Float(self.gpu_keep_warm_interval),
            ),
            (
                "gpu_keep_warm_idle_window",
                Value::Float(self.gpu_keep_warm_idle_window),
            ),
        ])
    }
}

/// `ModelSettings` (the global `model` section, not per-model settings).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSection {
    pub model_dirs: Value,
    pub model_dir: Value,
    pub model_fallback: Value,
    pub hide_helper_models: Value,
    pub single_model_mode: Value,
}

impl Default for ModelSection {
    fn default() -> Self {
        Self {
            model_dirs: Value::List(vec![]),
            model_dir: Value::Null,
            model_fallback: Value::Bool(false),
            hide_helper_models: Value::Bool(false),
            single_model_mode: Value::Bool(false),
        }
    }
}

impl ModelSection {
    /// `ModelSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("model", data)?;
        let mut model_dirs = get(d, "model_dirs", Value::List(vec![]));
        let model_dir = get_null(d, "model_dir");
        if !model_dirs.truthy() && model_dir.truthy() {
            model_dirs = Value::List(vec![model_dir.clone()]);
        }
        Ok(Self {
            model_dirs,
            model_dir,
            model_fallback: get(d, "model_fallback", Value::Bool(false)),
            hide_helper_models: get(d, "hide_helper_models", Value::Bool(false)),
            single_model_mode: get(d, "single_model_mode", Value::Bool(false)),
        })
    }

    /// `ModelSettings.to_dict`.
    pub fn to_dict(&self) -> Result<Value, ConfigError> {
        let model_dir = if self.model_dirs.truthy() {
            match &self.model_dirs {
                Value::List(items) => items.first().cloned().unwrap_or(Value::Null),
                Value::Str(s) => Value::Str(s.chars().take(1).collect()),
                other => {
                    return Err(ConfigError::value(
                        "model.model_dirs",
                        format!("'{}' object is not subscriptable", other.type_name()),
                    ));
                }
            }
        } else {
            self.model_dir.clone()
        };
        Ok(dict([
            ("model_dirs", self.model_dirs.clone()),
            ("model_dir", model_dir),
            ("model_fallback", self.model_fallback.clone()),
            ("hide_helper_models", self.hide_helper_models.clone()),
            ("single_model_mode", self.single_model_mode.clone()),
        ]))
    }
}

/// `MemorySettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct MemorySettings {
    pub prefill_memory_guard: Value,
    pub memory_guard_tier: String,
    pub memory_guard_custom_ceiling_gb: f64,
    pub soft_threshold: f64,
    pub hard_threshold: f64,
    pub prefill_safe_zone_ratio: f64,
    pub prefill_min_chunk_tokens: i128,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            prefill_memory_guard: Value::Bool(true),
            memory_guard_tier: "balanced".into(),
            memory_guard_custom_ceiling_gb: 0.0,
            soft_threshold: 0.85,
            hard_threshold: 0.95,
            prefill_safe_zone_ratio: 0.80,
            prefill_min_chunk_tokens: 32,
        }
    }
}

const MEMORY_GUARD_TIERS: [&str; 4] = ["safe", "balanced", "aggressive", "custom"];

impl MemorySettings {
    /// `MemorySettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("memory", data)?;
        let mut tier = get(d, "memory_guard_tier", str_value("balanced"))
            .py_str()
            .to_lowercase();
        if !MEMORY_GUARD_TIERS.contains(&tier.as_str()) {
            tier = "balanced".into();
        }
        let f =
            |key: &str, default: f64| float_of("memory", key, &get(d, key, Value::Float(default)));
        Ok(Self {
            prefill_memory_guard: get(d, "prefill_memory_guard", Value::Bool(true)),
            memory_guard_tier: tier,
            memory_guard_custom_ceiling_gb: f("memory_guard_custom_ceiling_gb", 0.0)?,
            soft_threshold: f("soft_threshold", 0.85)?,
            hard_threshold: f("hard_threshold", 0.95)?,
            prefill_safe_zone_ratio: f("prefill_safe_zone_ratio", 0.80)?,
            prefill_min_chunk_tokens: py_int(&get(d, "prefill_min_chunk_tokens", Value::Int(32)))
                .map_err(|m| {
                ConfigError::value("memory.prefill_min_chunk_tokens", m)
            })?,
        })
    }

    /// `MemorySettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("prefill_memory_guard", self.prefill_memory_guard.clone()),
            (
                "memory_guard_tier",
                Value::Str(self.memory_guard_tier.clone()),
            ),
            (
                "memory_guard_custom_ceiling_gb",
                Value::Float(self.memory_guard_custom_ceiling_gb),
            ),
            ("soft_threshold", Value::Float(self.soft_threshold)),
            ("hard_threshold", Value::Float(self.hard_threshold)),
            (
                "prefill_safe_zone_ratio",
                Value::Float(self.prefill_safe_zone_ratio),
            ),
            (
                "prefill_min_chunk_tokens",
                Value::Int(self.prefill_min_chunk_tokens),
            ),
        ])
    }
}

/// `SchedulerSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchedulerSettings {
    pub max_concurrent_requests: Value,
    pub embedding_batch_size: Value,
    pub chunked_prefill: bool,
    pub prefill_priority: Value,
    pub concurrent_priority: Value,
}

impl Default for SchedulerSettings {
    fn default() -> Self {
        Self {
            max_concurrent_requests: Value::Int(8),
            embedding_batch_size: Value::Int(32),
            chunked_prefill: false,
            prefill_priority: str_value("context"),
            concurrent_priority: str_value("balanced"),
        }
    }
}

const CONCURRENT_PRIORITIES: [&str; 3] = ["prefill", "balanced", "decode"];

impl SchedulerSettings {
    /// `SchedulerSettings.from_dict`, including the legacy key migrations.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("scheduler", data)?;
        let present = |key: &str| d.get(key).filter(|v| **v != Value::Null).cloned();
        let max_concurrent_requests = present("max_concurrent_requests")
            .or_else(|| present("max_num_seqs"))
            .or_else(|| present("completion_batch_size"))
            .unwrap_or(Value::Int(8));
        let mut prefill_priority = get(d, "prefill_priority", str_value("context"));
        if !matches!(prefill_priority.as_str(), Some("context" | "speed")) {
            prefill_priority = str_value("context");
        }
        let mut concurrent_priority = get_null(d, "concurrent_priority");
        if !concurrent_priority
            .as_str()
            .is_some_and(|p| CONCURRENT_PRIORITIES.contains(&p))
        {
            let fairness = get(d, "decode_fairness", Value::Bool(true));
            concurrent_priority = str_value(if fairness.truthy() {
                "balanced"
            } else {
                "prefill"
            });
        }
        Ok(Self {
            max_concurrent_requests,
            embedding_batch_size: get(d, "embedding_batch_size", Value::Int(32)),
            chunked_prefill: get(d, "chunked_prefill", Value::Bool(false)).truthy(),
            prefill_priority,
            concurrent_priority,
        })
    }

    /// `SchedulerSettings.decode_fairness`.
    pub fn decode_fairness(&self) -> bool {
        self.concurrent_priority.as_str() != Some("prefill")
    }

    /// `SchedulerSettings.to_dict`, which adds the legacy `decode_fairness` key.
    pub fn to_dict(&self) -> Value {
        dict([
            (
                "max_concurrent_requests",
                self.max_concurrent_requests.clone(),
            ),
            ("embedding_batch_size", self.embedding_batch_size.clone()),
            ("chunked_prefill", Value::Bool(self.chunked_prefill)),
            ("prefill_priority", self.prefill_priority.clone()),
            ("concurrent_priority", self.concurrent_priority.clone()),
            ("decode_fairness", Value::Bool(self.decode_fairness())),
        ])
    }
}

/// `CacheSettings`. `gdn_ssd_split_enabled` holds `None`, `true`, `false`,
/// or the invalid value Python keeps for `validate()` to report.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheSettings {
    pub enabled: Value,
    pub hot_cache_only: Value,
    pub ssd_cache_dir: Value,
    pub ssd_cache_max_size: Value,
    pub hot_cache_max_size: Value,
    pub hot_cache_write_through: bool,
    pub ane_compile_cache: bool,
    pub initial_cache_blocks: Value,
    pub gdn_ssd_split_enabled: Value,
    pub gdn_ssd_pending_max_size: Value,
    pub gdn_sidecar_state_dtype: String,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            enabled: Value::Bool(true),
            hot_cache_only: Value::Bool(false),
            ssd_cache_dir: Value::Null,
            ssd_cache_max_size: str_value("auto"),
            hot_cache_max_size: str_value("0"),
            hot_cache_write_through: false,
            ane_compile_cache: false,
            initial_cache_blocks: Value::Int(256),
            gdn_ssd_split_enabled: Value::Null,
            gdn_ssd_pending_max_size: str_value("512MB"),
            gdn_sidecar_state_dtype: "fp32".into(),
        }
    }
}

fn storage_to_split(mode: &str) -> Value {
    match mode {
        "auto" => Value::Null,
        "ssd" | "ssd_sidecar" => Value::Bool(true),
        "hot" | "embedded" => Value::Bool(false),
        other => str_value(other),
    }
}

impl CacheSettings {
    /// `CacheSettings.from_dict`, including the GDN storage mode reconciliation.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("cache", data)?;
        let mut hot_cache_max_size = get(d, "hot_cache_max_size", str_value("0"));
        if hot_cache_max_size
            .as_str()
            .is_some_and(|s| s.to_lowercase() == "auto")
        {
            hot_cache_max_size = str_value("0");
        }
        let split = match d.get("gdn_snapshot_storage").filter(|v| **v != Value::Null) {
            None => get_null(d, "gdn_ssd_split_enabled"),
            Some(mode) => {
                let normalized = mode.py_str().trim().to_lowercase();
                let split = storage_to_split(&normalized);
                // Python compares with `is not`: only None, True and False are identical objects.
                let identical = |a: &Value, b: &Value| {
                    matches!((a, b), (Value::Null, Value::Null))
                        || matches!((a, b), (Value::Bool(x), Value::Bool(y)) if x == y)
                };
                match d.get("gdn_ssd_split_enabled") {
                    Some(legacy) if normalized != "auto" && !identical(legacy, &split) => {
                        str_value("conflict")
                    }
                    _ => split,
                }
            }
        };
        Ok(Self {
            enabled: get(d, "enabled", Value::Bool(true)),
            hot_cache_only: get(d, "hot_cache_only", Value::Bool(false)),
            gdn_ssd_split_enabled: split,
            gdn_ssd_pending_max_size: get(d, "gdn_ssd_pending_max_size", str_value("512MB")),
            gdn_sidecar_state_dtype: get(d, "gdn_sidecar_precision", str_value("fp32"))
                .py_str()
                .to_lowercase(),
            ssd_cache_dir: get_null(d, "ssd_cache_dir"),
            ssd_cache_max_size: get(d, "ssd_cache_max_size", str_value("auto")),
            hot_cache_max_size,
            hot_cache_write_through: get(d, "hot_cache_write_through", Value::Bool(false)).truthy(),
            ane_compile_cache: get(d, "ane_compile_cache", Value::Bool(false)).truthy(),
            initial_cache_blocks: get(d, "initial_cache_blocks", Value::Int(256)),
        })
    }

    /// `CacheSettings.get_gdn_snapshot_storage`.
    pub fn gdn_snapshot_storage(&self) -> Value {
        match &self.gdn_ssd_split_enabled {
            Value::Null => str_value("auto"),
            Value::Bool(true) => str_value("ssd_sidecar"),
            Value::Bool(false) => str_value("embedded"),
            other => Value::Str(other.py_str()),
        }
    }

    /// `CacheSettings.get_gdn_ssd_split_enabled`; Python's `and` returns
    /// `enabled` itself when it is falsy.
    pub fn gdn_ssd_split_effective(&self) -> Value {
        match &self.gdn_ssd_split_enabled {
            Value::Bool(b) => Value::Bool(*b),
            Value::Null if !self.enabled.truthy() => self.enabled.clone(),
            Value::Null => Value::Bool(!self.hot_cache_only.truthy()),
            _ => Value::Bool(false),
        }
    }

    /// `CacheSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("enabled", self.enabled.clone()),
            ("hot_cache_only", self.hot_cache_only.clone()),
            ("gdn_ssd_split_enabled", self.gdn_ssd_split_effective()),
            ("gdn_snapshot_storage", self.gdn_snapshot_storage()),
            (
                "gdn_ssd_pending_max_size",
                self.gdn_ssd_pending_max_size.clone(),
            ),
            (
                "gdn_sidecar_precision",
                Value::Str(self.gdn_sidecar_state_dtype.clone()),
            ),
            ("ssd_cache_dir", self.ssd_cache_dir.clone()),
            ("ssd_cache_max_size", self.ssd_cache_max_size.clone()),
            ("hot_cache_max_size", self.hot_cache_max_size.clone()),
            (
                "hot_cache_write_through",
                Value::Bool(self.hot_cache_write_through),
            ),
            ("ane_compile_cache", Value::Bool(self.ane_compile_cache)),
            ("initial_cache_blocks", self.initial_cache_blocks.clone()),
        ])
    }
}

/// A raw-valued section whose `from_dict` is `data.get(key, default)` for
/// every field and whose `to_dict` writes the fields in declaration order.
#[derive(Debug, Clone, PartialEq)]
pub struct RawSection {
    name: &'static str,
    fields: Map,
}

impl RawSection {
    fn defaults(name: &'static str, spec: &[(&str, Value)]) -> Self {
        Self {
            name,
            fields: spec
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        }
    }

    fn from_spec(
        name: &'static str,
        spec: &[(&str, Value)],
        data: &Value,
    ) -> Result<Self, ConfigError> {
        let d = section(name, data)?;
        Ok(Self {
            name,
            fields: spec
                .iter()
                .map(|(k, v)| (k.to_string(), get(d, k, v.clone())))
                .collect(),
        })
    }

    /// The value of `key`, `Value::Null` when the section has no such field.
    pub fn get(&self, key: &str) -> &Value {
        self.fields.get(key).unwrap_or(&Value::Null)
    }

    /// Section name as it appears in `settings.json`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    fn set(&mut self, key: &str, value: Value) {
        self.fields.insert(key.to_string(), value);
    }

    /// The section as Python's `to_dict` returns it.
    pub fn to_dict(&self) -> Value {
        Value::Dict(self.fields.clone())
    }
}

macro_rules! raw_section {
    ($(#[$doc:meta])* $ty:ident, $name:literal, [$(($key:literal, $default:expr)),* $(,)?]) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $ty(pub RawSection);

        impl $ty {
            fn spec() -> Vec<(&'static str, Value)> {
                vec![$(($key, $default)),*]
            }

            /// Python `from_dict`.
            pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
                RawSection::from_spec($name, &Self::spec(), data).map(Self)
            }

            /// Python `to_dict`.
            pub fn to_dict(&self) -> Value {
                self.0.to_dict()
            }
        }

        impl Default for $ty {
            fn default() -> Self {
                Self(RawSection::defaults($name, &Self::spec()))
            }
        }
    };
}

raw_section!(
    /// `MCPSettings`.
    McpSettings, "mcp", [("config_path", Value::Null), ("expose_tools", Value::Bool(true))]
);
raw_section!(
    /// `HuggingFaceSettings`.
    HuggingFaceSettings, "huggingface",
    [("endpoint", str_value("")), ("hf_cache_enabled", Value::Bool(true)), ("token", str_value(""))]
);
raw_section!(
    /// `ModelScopeSettings`.
    ModelScopeSettings, "modelscope", [("endpoint", str_value(""))]
);
raw_section!(
    /// `NetworkSettings`.
    NetworkSettings, "network",
    [("http_proxy", str_value("")), ("https_proxy", str_value("")), ("no_proxy", str_value("")), ("ca_bundle", str_value(""))]
);
raw_section!(
    /// `SamplingSettings`.
    SamplingSettings, "sampling",
    [
        ("max_context_window", Value::Int(32768)),
        ("max_context_window_policy", Value::Null),
        ("max_tokens", Value::Int(32768)),
        ("temperature", Value::Float(1.0)),
        ("top_p", Value::Float(0.95)),
        ("top_k", Value::Int(0)),
        ("repetition_penalty", Value::Float(1.0)),
    ]
);
raw_section!(
    /// `LoggingSettings`.
    LoggingSettings, "logging", [("log_dir", Value::Null), ("retention_days", Value::Int(7))]
);
raw_section!(
    /// `UsageSettings`.
    UsageSettings, "usage", [("usage_history", Value::Bool(true))]
);
raw_section!(
    /// `ClaudeCodeSettings`.
    ClaudeCodeSettings, "claude_code",
    [
        ("mode", str_value("cloud")),
        ("opus_model", Value::Null),
        ("sonnet_model", Value::Null),
        ("haiku_model", Value::Null),
        ("desktop_enabled", Value::Bool(false)),
    ]
);
raw_section!(
    /// `ModelIdleTimeoutSettings`.
    IdleTimeoutSettings, "idle_timeout", [("idle_timeout_seconds", Value::Null)]
);

/// `TLSSettings`; empty or falsy certificate paths become `""`.
#[derive(Debug, Clone, PartialEq)]
pub struct TlsSettings(pub RawSection);

impl TlsSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("enabled", Value::Bool(false)),
            ("port", Value::Int(8443)),
            ("cert_file", str_value("")),
            ("key_file", str_value("")),
        ]
    }

    /// `TLSSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("tls", &Self::spec(), data)?;
        for key in ["cert_file", "key_file"] {
            if !raw.get(key).truthy() {
                raw.set(key, str_value(""));
            }
        }
        Ok(Self(raw))
    }

    /// `TLSSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for TlsSettings {
    fn default() -> Self {
        Self(RawSection::defaults("tls", &Self::spec()))
    }
}

/// `UISettings`; layout and theme are kept only when they are dicts.
#[derive(Debug, Clone, PartialEq)]
pub struct UiSettings(pub RawSection);

impl UiSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("language", str_value("en")),
            ("dashboard_layout", Value::Null),
            ("custom_theme", Value::Null),
        ]
    }

    /// `UISettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("ui", &Self::spec(), data)?;
        for key in ["dashboard_layout", "custom_theme"] {
            if raw.get(key).as_dict().is_none() {
                raw.set(key, Value::Null);
            }
        }
        Ok(Self(raw))
    }

    /// `UISettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for UiSettings {
    fn default() -> Self {
        Self(RawSection::defaults("ui", &Self::spec()))
    }
}

/// `AuthSettings`; `sub_keys` holds the `SubKeyEntry` dicts in order.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthSettings {
    pub api_key: Value,
    pub secret_key: Value,
    pub skip_api_key_verification: Value,
    pub allow_unauthenticated_inference: Value,
    pub sub_keys: Vec<Map>,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            api_key: Value::Null,
            secret_key: Value::Null,
            skip_api_key_verification: Value::Bool(false),
            allow_unauthenticated_inference: Value::Bool(false),
            sub_keys: Vec::new(),
        }
    }
}

impl AuthSettings {
    /// `AuthSettings.from_dict` with `SubKeyEntry.from_dict` for each sub key.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("auth", data)?;
        let mut sub_keys = Vec::new();
        match get(d, "sub_keys", Value::List(vec![])) {
            Value::List(items) => {
                for item in &items {
                    let entry = section("auth.sub_keys", item)?;
                    let mut out = Map::new();
                    for key in ["key", "name", "created_at"] {
                        out.insert(key.to_string(), get(entry, key, str_value("")));
                    }
                    sub_keys.push(out);
                }
            }
            other => {
                return Err(ConfigError::value(
                    "auth.sub_keys",
                    format!("'{}' object is not iterable", other.type_name()),
                ));
            }
        }
        Ok(Self {
            api_key: get_null(d, "api_key"),
            secret_key: get_null(d, "secret_key"),
            skip_api_key_verification: get(d, "skip_api_key_verification", Value::Bool(false)),
            allow_unauthenticated_inference: get(
                d,
                "allow_unauthenticated_inference",
                Value::Bool(false),
            ),
            sub_keys,
        })
    }

    /// `AuthSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("api_key", self.api_key.clone()),
            ("secret_key", self.secret_key.clone()),
            (
                "skip_api_key_verification",
                self.skip_api_key_verification.clone(),
            ),
            (
                "allow_unauthenticated_inference",
                self.allow_unauthenticated_inference.clone(),
            ),
            (
                "sub_keys",
                Value::List(self.sub_keys.iter().cloned().map(Value::Dict).collect()),
            ),
        ])
    }
}

/// `IntegrationSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationSettings(pub RawSection);

impl IntegrationSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("codex_model", Value::Null),
            ("opencode_model", Value::Null),
            ("openclaw_model", Value::Null),
            ("hermes_model", Value::Null),
            ("pi_model", Value::Null),
            ("vibe_model", Value::Null),
            ("copilot_model", Value::Null),
            ("dsh_model", Value::Null),
            ("openclaw_tools_profile", str_value("coding")),
            ("markitdown_enabled", Value::Bool(true)),
            ("markitdown_expose_model", Value::Bool(false)),
            ("markitdown_max_file_size_mb", Value::Int(25)),
            ("markitdown_max_files_per_request", Value::Int(5)),
            ("markitdown_pdf_processing_engine", str_value("markitdown")),
            ("macos_say_enabled", Value::Bool(false)),
            ("web_search_provider", str_value("ddgs")),
            ("web_search_brave_api_key", str_value("")),
            ("web_search_searxng_url", str_value("")),
            ("web_search_ddgs_backends", str_value("")),
            ("web_search_max_results", Value::Int(3)),
            ("web_search_content_mode", str_value("snippet")),
            ("web_search_content_truncate", Value::Bool(true)),
            ("web_search_content_max_chars", Value::Int(20000)),
            ("splash_path", Value::Null),
            ("splash_kv_format", str_value("int8")),
            ("splash_activations", str_value("bf16")),
            ("splash_max_memory_gb", Value::Null),
            ("splash_ssd_cache_gb", Value::Null),
            ("splash_sparse_kv_memory_gb", Value::Null),
            ("splash_ane_prefill", Value::Bool(true)),
            ("splash_max_concurrent_requests", Value::Null),
            ("splash_strict_thinking", Value::Bool(false)),
            ("transformers_engine_enabled", Value::Bool(false)),
            ("latest_transformers_enabled", Value::Bool(false)),
        ]
    }

    /// `IntegrationSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("integrations", &Self::spec(), data)?;
        let say = raw.get("macos_say_enabled").truthy();
        raw.set("macos_say_enabled", Value::Bool(say));
        if !raw.get("splash_path").truthy() {
            raw.set("splash_path", Value::Null);
        }
        Ok(Self(raw))
    }

    /// `IntegrationSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self(RawSection::defaults("integrations", &Self::spec()))
    }
}

/// Section names in the order `GlobalSettings.save` writes them.
pub const SECTION_NAMES: [&str; 18] = [
    "server",
    "model",
    "memory",
    "scheduler",
    "cache",
    "auth",
    "mcp",
    "huggingface",
    "modelscope",
    "network",
    "tls",
    "sampling",
    "logging",
    "claude_code",
    "integrations",
    "ui",
    "usage",
    "idle_timeout",
];

/// `<Section>.from_dict(data).to_dict()` for the section called `name`.
pub fn section_round_trip(name: &str, data: &Value) -> Result<Value, ConfigError> {
    Ok(match name {
        "server" => ServerSettings::from_dict(data)?.to_dict(),
        "model" => ModelSection::from_dict(data)?.to_dict()?,
        "memory" => MemorySettings::from_dict(data)?.to_dict(),
        "scheduler" => SchedulerSettings::from_dict(data)?.to_dict(),
        "cache" => CacheSettings::from_dict(data)?.to_dict(),
        "auth" => AuthSettings::from_dict(data)?.to_dict(),
        "mcp" => McpSettings::from_dict(data)?.to_dict(),
        "huggingface" => HuggingFaceSettings::from_dict(data)?.to_dict(),
        "modelscope" => ModelScopeSettings::from_dict(data)?.to_dict(),
        "network" => NetworkSettings::from_dict(data)?.to_dict(),
        "tls" => TlsSettings::from_dict(data)?.to_dict(),
        "sampling" => SamplingSettings::from_dict(data)?.to_dict(),
        "logging" => LoggingSettings::from_dict(data)?.to_dict(),
        "claude_code" => ClaudeCodeSettings::from_dict(data)?.to_dict(),
        "integrations" => IntegrationSettings::from_dict(data)?.to_dict(),
        "ui" => UiSettings::from_dict(data)?.to_dict(),
        "usage" => UsageSettings::from_dict(data)?.to_dict(),
        "idle_timeout" => IdleTimeoutSettings::from_dict(data)?.to_dict(),
        other => {
            return Err(ConfigError::value(
                "settings",
                format!("unknown section {other:?}"),
            ));
        }
    })
}
```

Replace `native/crates/omlx-config/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod pyconv;
pub mod pyjson;
pub mod sections;

pub use error::ConfigError;
```

- [ ] **Step 4: Run the tests and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test golden_sections`
Expected: `test sections_round_trip_like_python ... ok` and `test result: ok. 1 passed` (135 cases).
Run: `cd native && cargo fmt -p omlx-config --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-config
git commit -m "feat(omlx-config): settings sections with Python from_dict/to_dict parity" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 4: omlx-config load, serialize and validate

**Model:** opus
**Chain:** config
**Depends on:** 3

**Files:**
- Create: `native/crates/omlx-config/src/settings.rs`, `native/crates/omlx-config/src/net.rs`, `native/crates/omlx-config/src/validate.rs`
- Modify: `native/crates/omlx-config/src/lib.rs`
- Test: `native/crates/omlx-config/tests/golden_files.rs`

**Interfaces:**
- Consumes: all of `sections` (Task 3), `pyjson`, `pyconv::parse_size`, `ConfigError` (Task 2); `files.jsonl` (Task 1).
- Produces:
  - `settings`: `pub const SETTINGS_VERSION: &str = "1.0"`; `pub struct Settings { pub server, pub model, pub memory, pub scheduler, pub cache, pub auth, pub mcp, pub huggingface, pub modelscope, pub network, pub tls, pub sampling, pub logging, pub claude_code, pub integrations, pub ui, pub usage, pub idle_timeout }` (derives `Debug, Clone, PartialEq, Default`); `pub enum Loaded { Parsed(Settings), Corrupt(Settings) }`; `Settings::from_value(&Value) -> Result<Settings, ConfigError>`, `Settings::load_text(&str) -> Result<Loaded, ConfigError>`, `Settings::to_value(&self) -> Result<Value, ConfigError>` (section order of `GlobalSettings.save`), `Settings::to_json_string(&self) -> Result<String, ConfigError>`; `pub fn read_text(path: &Path) -> Result<String, ConfigError>`.
  - `net`: `pub fn is_valid_hostname(&str) -> bool`, `pub fn is_valid_bind_host(&str) -> bool`, `pub fn is_loopback_bind_host(&str) -> bool`, `pub fn is_loopback_bind(&str) -> bool` (ports of `omlx/utils/network.py`; IPv6 scope ids are not accepted).
  - `validate`: `pub trait TlsPairCheck { fn check(&self, cert_file: &str, key_file: &str) -> Option<String>; }`, `pub struct OpenFilesCheck` (reports `TLS certificate chain and private key cannot be loaded: [Errno N] <strerror>` when a file cannot be opened; no PEM parsing), `Settings::validate(&self) -> Result<Vec<String>, ConfigError>`, `Settings::validate_with(&self, &dyn TlsPairCheck) -> Result<Vec<String>, ConfigError>`. Messages are copied from `GlobalSettings.validate` (`omlx/settings.py` lines ~1526-1817); the two set-valued messages list members sorted (`{'critical', 'debug', 'error', 'info', 'trace', 'warning'}`, `{'chunk', 'comment', 'off'}`), matching the canonicalized goldens.

- [ ] **Step 1: Write the failing test**

Create `native/crates/omlx-config/tests/golden_files.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};
use omlx_config::{Loaded, Settings};

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| pyjson::parse(line).unwrap())
        .collect()
}

fn field<'a>(case: &'a Value, key: &str) -> Option<&'a Value> {
    case.as_dict().unwrap().get(key)
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    field(case, key).and_then(Value::as_str).unwrap()
}

#[test]
fn files_serialize_like_python() {
    let cases = cases("files.jsonl");
    assert_eq!(cases.len(), 128);
    let mut corrupt = 0;
    for case in &cases {
        let loaded = Settings::load_text(text(case, "input")).unwrap();
        let settings = match loaded {
            Loaded::Parsed(s) => {
                assert_eq!(field(case, "corrupt"), Some(&Value::Bool(false)));
                s
            }
            Loaded::Corrupt(s) => {
                corrupt += 1;
                assert_eq!(field(case, "corrupt"), Some(&Value::Bool(true)));
                s
            }
        };
        assert_eq!(
            &settings.to_json_string().unwrap(),
            text(case, "output"),
            "input {}",
            text(case, "input")
        );
    }
    assert_eq!(corrupt, 2);
}

#[test]
fn files_validate_like_python() {
    let cases = cases("files.jsonl");
    let mut with_errors = 0;
    for case in &cases {
        let settings = match Settings::load_text(text(case, "input")).unwrap() {
            Loaded::Parsed(s) | Loaded::Corrupt(s) => s,
        };
        let Some(Value::List(want)) = field(case, "errors") else {
            panic!("no errors field")
        };
        let want: Vec<&str> = want.iter().map(|m| m.as_str().unwrap()).collect();
        let got = settings.validate().unwrap();
        if !want.is_empty() {
            with_errors += 1;
        }
        assert_eq!(got, want, "input {}", text(case, "input"));
    }
    assert_eq!(with_errors, 54);
}
```

- [ ] **Step 2: Run it and see it fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test golden_files`
Expected: compile failure `error[E0432]: unresolved imports `omlx_config::Loaded`, `omlx_config::Settings``.

- [ ] **Step 3: Implement**

Create `native/crates/omlx-config/src/settings.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `GlobalSettings`: the whole of `settings.json`.

use std::path::Path;

use crate::error::ConfigError;
use crate::pyjson::{self, Map, Value};
use crate::sections::{
    AuthSettings, CacheSettings, ClaudeCodeSettings, HuggingFaceSettings, IdleTimeoutSettings,
    IntegrationSettings, LoggingSettings, McpSettings, MemorySettings, ModelScopeSettings,
    ModelSection, NetworkSettings, SamplingSettings, SchedulerSettings, ServerSettings,
    TlsSettings, UiSettings, UsageSettings,
};

/// The version string `GlobalSettings.save` writes.
pub const SETTINGS_VERSION: &str = "1.0";

/// All sections of `settings.json`, as `GlobalSettings` holds them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    pub server: ServerSettings,
    pub model: ModelSection,
    pub memory: MemorySettings,
    pub scheduler: SchedulerSettings,
    pub cache: CacheSettings,
    pub auth: AuthSettings,
    pub mcp: McpSettings,
    pub huggingface: HuggingFaceSettings,
    pub modelscope: ModelScopeSettings,
    pub network: NetworkSettings,
    pub tls: TlsSettings,
    pub sampling: SamplingSettings,
    pub logging: LoggingSettings,
    pub claude_code: ClaudeCodeSettings,
    pub integrations: IntegrationSettings,
    pub ui: UiSettings,
    pub usage: UsageSettings,
    pub idle_timeout: IdleTimeoutSettings,
}

/// What `load_text` found.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// The text parsed and every present section was applied.
    Parsed(Settings),
    /// The text is not JSON; Python logs, quarantines the file and uses defaults.
    Corrupt(Settings),
}

impl Settings {
    /// Applies the sections present in a parsed document over the defaults,
    /// as `GlobalSettings._load_from_file` does.
    pub fn from_value(data: &Value) -> Result<Self, ConfigError> {
        let root = data.as_dict().ok_or_else(|| {
            ConfigError::value(
                "settings",
                format!("'{}' object has no attribute 'get'", data.type_name()),
            )
        })?;
        let mut s = Settings::default();
        let has = |key: &str| root.get(key);
        if let Some(v) = has("server") {
            s.server = ServerSettings::from_dict(v)?;
        }
        if let Some(v) = has("model") {
            s.model = ModelSection::from_dict(v)?;
        }
        if let Some(v) = has("memory") {
            s.memory = MemorySettings::from_dict(v)?;
        }
        if let Some(v) = has("scheduler") {
            s.scheduler = SchedulerSettings::from_dict(v)?;
        }
        if let Some(v) = has("cache") {
            s.cache = CacheSettings::from_dict(v)?;
        }
        if let Some(v) = has("auth") {
            s.auth = AuthSettings::from_dict(v)?;
        }
        if let Some(v) = has("mcp") {
            s.mcp = McpSettings::from_dict(v)?;
        }
        if let Some(v) = has("huggingface") {
            s.huggingface = HuggingFaceSettings::from_dict(v)?;
        }
        if let Some(v) = has("modelscope") {
            s.modelscope = ModelScopeSettings::from_dict(v)?;
        }
        if let Some(v) = has("network") {
            s.network = NetworkSettings::from_dict(v)?;
        }
        if let Some(v) = has("tls") {
            s.tls = TlsSettings::from_dict(v)?;
        }
        if let Some(v) = has("sampling") {
            s.sampling = SamplingSettings::from_dict(v)?;
        }
        if let Some(v) = has("logging") {
            s.logging = LoggingSettings::from_dict(v)?;
        }
        if let Some(v) = has("claude_code") {
            s.claude_code = ClaudeCodeSettings::from_dict(v)?;
        }
        if let Some(v) = has("integrations") {
            s.integrations = IntegrationSettings::from_dict(v)?;
        }
        if let Some(v) = has("ui") {
            s.ui = UiSettings::from_dict(v)?;
        }
        if let Some(v) = has("usage") {
            s.usage = UsageSettings::from_dict(v)?;
        }
        if let Some(v) = has("idle_timeout") {
            s.idle_timeout = IdleTimeoutSettings::from_dict(v)?;
        }
        Ok(s)
    }

    /// Loads the text of a `settings.json`. Invalid JSON yields `Loaded::Corrupt`
    /// with defaults; a section Python cannot convert yields an error.
    pub fn load_text(text: &str) -> Result<Loaded, ConfigError> {
        match pyjson::parse(text) {
            Ok(value) => Settings::from_value(&value).map(Loaded::Parsed),
            Err(_) => Ok(Loaded::Corrupt(Settings::default())),
        }
    }

    /// The document `GlobalSettings.save` writes, before `ensure_directories`.
    pub fn to_value(&self) -> Result<Value, ConfigError> {
        let mut root = Map::new();
        root.insert("version".into(), Value::Str(SETTINGS_VERSION.into()));
        root.insert("server".into(), self.server.to_dict());
        root.insert("model".into(), self.model.to_dict()?);
        root.insert("memory".into(), self.memory.to_dict());
        root.insert("scheduler".into(), self.scheduler.to_dict());
        root.insert("cache".into(), self.cache.to_dict());
        root.insert("auth".into(), self.auth.to_dict());
        root.insert("mcp".into(), self.mcp.to_dict());
        root.insert("huggingface".into(), self.huggingface.to_dict());
        root.insert("modelscope".into(), self.modelscope.to_dict());
        root.insert("network".into(), self.network.to_dict());
        root.insert("tls".into(), self.tls.to_dict());
        root.insert("sampling".into(), self.sampling.to_dict());
        root.insert("logging".into(), self.logging.to_dict());
        root.insert("claude_code".into(), self.claude_code.to_dict());
        root.insert("integrations".into(), self.integrations.to_dict());
        root.insert("ui".into(), self.ui.to_dict());
        root.insert("usage".into(), self.usage.to_dict());
        root.insert("idle_timeout".into(), self.idle_timeout.to_dict());
        Ok(Value::Dict(root))
    }

    /// `json.dumps(data, indent=2)` of `to_value`.
    pub fn to_json_string(&self) -> Result<String, ConfigError> {
        self.to_value().map(|v| pyjson::dumps_indent2(&v))
    }
}

/// Reads `path` as `GlobalSettings._load_from_file` does.
pub fn read_text(path: &Path) -> Result<String, ConfigError> {
    std::fs::read_to_string(path).map_err(|e| ConfigError::io(path, e))
}
```

Create `native/crates/omlx-config/src/net.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Host checks from `omlx/utils/network.py` used by settings validation.

use std::net::IpAddr;

fn is_valid_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// `is_valid_hostname`.
pub fn is_valid_hostname(value: &str) -> bool {
    if value.is_empty() || value.len() > 253 {
        return false;
    }
    let candidate = value.strip_suffix('.').unwrap_or(value);
    let labels: Vec<&str> = candidate.split('.').collect();
    if labels.len() > 1
        && !labels
            .last()
            .is_some_and(|l| l.bytes().any(|b| b.is_ascii_alphabetic()))
    {
        return false;
    }
    labels.iter().all(|label| is_valid_label(label))
}

fn is_dotted_digits(value: &str) -> bool {
    let mut parts = value.split('.');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    digits(first) && !rest.is_empty() && rest.iter().all(|p| digits(p))
}

/// `is_valid_bind_host`.
pub fn is_valid_bind_host(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    if value.parse::<IpAddr>().is_ok() {
        return true;
    }
    if is_dotted_digits(value) {
        return false;
    }
    is_valid_hostname(value)
}

/// `is_loopback_bind_host`.
pub fn is_loopback_bind_host(value: &str) -> bool {
    let candidate = value.trim();
    if candidate.is_empty() {
        return false;
    }
    if candidate.trim_end_matches('.').to_lowercase() == "localhost" {
        return true;
    }
    match candidate.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(IpAddr::V6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

/// `is_loopback_bind`: every comma-separated host is loopback-only.
pub fn is_loopback_bind(value: &str) -> bool {
    let hosts: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .collect();
    !hosts.is_empty() && hosts.iter().all(|h| is_loopback_bind_host(h))
}
```

Create `native/crates/omlx-config/src/validate.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `GlobalSettings.validate`, message for message.

use std::path::Path;

use crate::error::ConfigError;
use crate::net::{is_loopback_bind, is_valid_bind_host};
use crate::pyconv::parse_size;
use crate::pyjson::{Value, float_repr};
use crate::settings::Settings;

/// Checks that a TLS certificate chain and key can be loaded; returns the
/// message `tls_config_error` produces when they cannot.
pub trait TlsPairCheck {
    /// `None` when the pair loads.
    fn check(&self, cert_file: &str, key_file: &str) -> Option<String>;
}

/// Reports files that cannot be opened with Python's `[Errno N] text` form.
/// It does not parse the PEM data or match the key to the certificate.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenFilesCheck;

fn expand_user(path: &str) -> String {
    match (path.strip_prefix('~'), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{home}{rest}")
        }
        _ => path.to_string(),
    }
}

impl TlsPairCheck for OpenFilesCheck {
    fn check(&self, cert_file: &str, key_file: &str) -> Option<String> {
        for file in [cert_file, key_file] {
            if let Err(err) = std::fs::File::open(Path::new(&expand_user(file))) {
                let code = err.raw_os_error().unwrap_or(0);
                let text = err.to_string();
                let text = text.split(" (os error").next().unwrap_or(&text).to_string();
                return Some(format!(
                    "TLS certificate chain and private key cannot be loaded: [Errno {code}] {text}"
                ));
            }
        }
        None
    }
}

fn type_error(context: &str, a: &Value) -> ConfigError {
    ConfigError::value(
        context,
        format!("comparison not supported for '{}'", a.type_name()),
    )
}

fn number(context: &str, v: &Value) -> Result<f64, ConfigError> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(type_error(context, other)),
    }
}

fn lt(context: &str, v: &Value, bound: f64) -> Result<bool, ConfigError> {
    Ok(number(context, v)? < bound)
}

fn le(context: &str, v: &Value, bound: f64) -> Result<bool, ConfigError> {
    Ok(number(context, v)? <= bound)
}

fn in_range(context: &str, v: &Value, low: f64, high: f64) -> Result<bool, ConfigError> {
    let n = number(context, v)?;
    Ok(low <= n && n <= high)
}

fn str_of<'a>(context: &str, v: &'a Value) -> Result<&'a str, ConfigError> {
    v.as_str().ok_or_else(|| {
        ConfigError::value(
            context,
            format!("'{}' object has no attribute 'lower'", v.type_name()),
        )
    })
}

fn require_http(
    errors: &mut Vec<String>,
    label: &str,
    value: &Value,
    quote: bool,
) -> Result<(), ConfigError> {
    if !value.truthy() {
        return Ok(());
    }
    let text = str_of(label, value)?.trim();
    if !text.is_empty() && !(text.starts_with("http://") || text.starts_with("https://")) {
        if quote {
            errors.push(format!(
                "Invalid {label}: '{text}' (must start with http:// or https://)"
            ));
        } else {
            errors.push(format!(
                "Invalid {label}: {text} (must start with http:// or https://)"
            ));
        }
    }
    Ok(())
}

fn size_check(errors: &mut Vec<String>, name: &str, value: &Value, positive: bool) {
    match parse_size(value) {
        Ok(size) if positive && size <= 0 => errors.push(format!("{name} must be positive")),
        Ok(_) => {}
        Err(message) => errors.push(format!("Invalid {name}: {message}")),
    }
}

impl Settings {
    /// `GlobalSettings.validate` with the default TLS check.
    pub fn validate(&self) -> Result<Vec<String>, ConfigError> {
        self.validate_with(&OpenFilesCheck)
    }

    /// `GlobalSettings.validate`. An `Err` stands for an exception Python raises
    /// from `validate()` itself (a comparison between incompatible types).
    pub fn validate_with(&self, tls: &dyn TlsPairCheck) -> Result<Vec<String>, ConfigError> {
        let mut errors = Vec::new();
        let server = &self.server;
        let auth = &self.auth;
        let tls_section = &self.tls.0;

        if !matches!(auth.allow_unauthenticated_inference, Value::Bool(_)) {
            errors.push("auth.allow_unauthenticated_inference must be a boolean".into());
        }

        let tls_port = tls_section.get("port");
        if !in_range("server.port", &server.port, 1.0, 65535.0)? {
            errors.push(format!(
                "Invalid port: {} (must be 1-65535)",
                server.port.py_str()
            ));
        }
        if !in_range("tls.port", tls_port, 1.0, 65535.0)? {
            errors.push(format!(
                "Invalid TLS port: {} (must be 1-65535)",
                tls_port.py_str()
            ));
        } else if tls_section.get("enabled").truthy()
            && number("tls.port", tls_port)? == number("server.port", &server.port)?
        {
            errors.push("TLS port must differ from the local HTTP port".into());
        }

        let host_parts: Vec<&str> = server
            .host
            .split(',')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .collect();
        let mut hosts_valid = !host_parts.is_empty();
        if host_parts.is_empty() {
            errors.push("Server host cannot be empty".into());
        } else {
            for host in &host_parts {
                if !is_valid_bind_host(host) {
                    hosts_valid = false;
                    errors.push(format!(
                        "Invalid host: {} (must be a hostname or IP address)",
                        Value::Str((*host).to_string()).py_repr()
                    ));
                }
            }
        }
        if hosts_valid && !is_loopback_bind(&server.host) {
            if auth.skip_api_key_verification.truthy() {
                errors.push(format!(
                    "API key verification cannot be skipped when binding to a non-loopback host ({}).",
                    server.host
                ));
            } else if !auth.api_key.as_str().is_some_and(|k| !k.trim().is_empty()) {
                errors.push(format!(
                    "An API key is required when binding to a non-loopback host ({}). Set --api-key or OMLX_API_KEY, or bind to 127.0.0.1.",
                    server.host
                ));
            }
        }

        let log_level = str_of("server.log_level", &server.log_level)?;
        if !["trace", "debug", "info", "warning", "error", "critical"]
            .contains(&log_level.to_lowercase().as_str())
        {
            errors.push(format!(
                "Invalid log_level: {log_level} (must be one of {{'critical', 'debug', 'error', 'info', 'trace', 'warning'}})"
            ));
        }
        if !matches!(
            server.sse_keepalive_mode.as_str(),
            Some("chunk" | "comment" | "off")
        ) {
            errors.push(format!(
                "Invalid sse_keepalive_mode: {} (must be one of {{'chunk', 'comment', 'off'}})",
                server.sse_keepalive_mode.py_str()
            ));
        }

        size_check(
            &mut errors,
            "max_audio_upload_size",
            &server.max_audio_upload_size,
            true,
        );
        size_check(
            &mut errors,
            "max_image_upload_size",
            &server.max_image_upload_size,
            true,
        );
        size_check(
            &mut errors,
            "max_request_body_size",
            &server.max_request_body_size,
            true,
        );
        if lt(
            "server.max_image_side_length",
            &server.max_image_side_length,
            0.0,
        )? {
            errors.push("max_image_side_length must be non-negative".into());
        }

        let tls_enabled = tls_section.get("enabled");
        if !matches!(tls_enabled, Value::Bool(_)) {
            errors.push("tls.enabled must be a boolean".into());
        } else if tls_enabled.truthy() {
            let cert = tls_section.get("cert_file");
            let key = tls_section.get("key_file");
            if !cert.truthy() || !key.truthy() {
                errors.push("TLS requires both a certificate chain and a private key.".into());
            } else if let Some(message) = tls.check(&cert.py_str(), &key.py_str()) {
                errors.push(message);
            }
        }
        if tls_enabled.truthy() && server.distributed_inference_enabled.truthy() {
            errors.push("TLS cannot be enabled together with distributed inference".into());
        }
        if !server.gpu_keep_warm_interval.is_finite() {
            errors.push("gpu_keep_warm_interval must be finite".into());
        }
        if !server.gpu_keep_warm_idle_window.is_finite() {
            errors.push("gpu_keep_warm_idle_window must be finite".into());
        }

        let memory = &self.memory;
        if memory.memory_guard_tier == "custom" && memory.memory_guard_custom_ceiling_gb <= 0.0 {
            errors.push(
                "memory_guard_custom_ceiling_gb must be > 0 when memory_guard_tier is 'custom'"
                    .into(),
            );
        }
        if !(0.5..=0.99).contains(&memory.prefill_safe_zone_ratio) {
            errors.push(format!(
                "prefill_safe_zone_ratio must be in [0.5, 0.99], got {}",
                float_repr(memory.prefill_safe_zone_ratio)
            ));
        }
        if !(1..=1024).contains(&memory.prefill_min_chunk_tokens) {
            errors.push(format!(
                "prefill_min_chunk_tokens must be in [1, 1024], got {}",
                memory.prefill_min_chunk_tokens
            ));
        }

        let scheduler = &self.scheduler;
        if le(
            "scheduler.max_concurrent_requests",
            &scheduler.max_concurrent_requests,
            0.0,
        )? {
            errors.push(format!(
                "Invalid max_concurrent_requests: {} (must be > 0)",
                scheduler.max_concurrent_requests.py_str()
            ));
        }
        if le(
            "scheduler.embedding_batch_size",
            &scheduler.embedding_batch_size,
            0.0,
        )? {
            errors.push(format!(
                "Invalid embedding_batch_size: {} (must be > 0)",
                scheduler.embedding_batch_size.py_str()
            ));
        }

        let cache = &self.cache;
        if cache.gdn_ssd_split_enabled == Value::Bool(true) && cache.hot_cache_only.truthy() {
            errors.push("gdn_ssd_split_enabled cannot be used with hot_cache_only".into());
        }
        size_check(
            &mut errors,
            "gdn_ssd_pending_max_size",
            &cache.gdn_ssd_pending_max_size,
            true,
        );
        if !["fp32", "bf16", "int8", "rht_int8", "rht_int16"]
            .contains(&cache.gdn_sidecar_state_dtype.as_str())
        {
            errors.push(
                "gdn_sidecar_state_dtype must be one of: fp32, bf16, int8, rht_int8, rht_int16"
                    .into(),
            );
        }
        if !matches!(cache.gdn_ssd_split_enabled, Value::Null | Value::Bool(_)) {
            errors.push("gdn_snapshot_storage must be one of: auto, ssd_sidecar, embedded".into());
        }
        let ssd_max = str_of("cache.ssd_cache_max_size", &cache.ssd_cache_max_size)?;
        if ssd_max.to_lowercase() != "auto" {
            size_check(
                &mut errors,
                "ssd_cache_max_size",
                &cache.ssd_cache_max_size,
                true,
            );
        }
        match parse_size(&cache.hot_cache_max_size) {
            Ok(size) if size < 0 => errors.push("hot_cache_max_size must be non-negative".into()),
            Ok(_) => {}
            Err(_)
                if str_of("cache.hot_cache_max_size", &cache.hot_cache_max_size)?
                    .trim()
                    .to_lowercase()
                    == "auto" =>
            {
                errors.push(
                    "Invalid hot_cache_max_size: 'auto' is not supported; use '0' to disable or a size like '8GB'".into(),
                );
            }
            Err(message) => errors.push(format!("Invalid hot_cache_max_size: {message}")),
        }
        if le(
            "cache.initial_cache_blocks",
            &cache.initial_cache_blocks,
            0.0,
        )? {
            errors.push(format!(
                "Invalid initial_cache_blocks: {} (must be > 0)",
                cache.initial_cache_blocks.py_str()
            ));
        }

        let sampling = &self.sampling.0;
        let policy = sampling.get("max_context_window_policy");
        if *policy != Value::Null && le("sampling.max_context_window_policy", policy, 0.0)? {
            errors.push(format!(
                "Invalid sampling max_context_window_policy: {} (must be > 0)",
                policy.py_str()
            ));
        }
        let max_tokens = sampling.get("max_tokens");
        if le("sampling.max_tokens", max_tokens, 0.0)? {
            errors.push(format!(
                "Invalid sampling max_tokens: {} (must be > 0)",
                max_tokens.py_str()
            ));
        }
        let temperature = sampling.get("temperature");
        if !in_range("sampling.temperature", temperature, 0.0, 2.0)? {
            errors.push(format!(
                "Invalid sampling temperature: {} (must be 0.0-2.0)",
                temperature.py_str()
            ));
        }
        let top_p = sampling.get("top_p");
        if !in_range("sampling.top_p", top_p, 0.0, 1.0)? {
            errors.push(format!(
                "Invalid sampling top_p: {} (must be 0.0-1.0)",
                top_p.py_str()
            ));
        }
        let top_k = sampling.get("top_k");
        if lt("sampling.top_k", top_k, 0.0)? {
            errors.push(format!(
                "Invalid sampling top_k: {} (must be >= 0)",
                top_k.py_str()
            ));
        }

        let mode = self.claude_code.0.get("mode");
        if !matches!(mode.as_str(), Some("local" | "cloud")) {
            errors.push(format!(
                "Invalid claude_code mode: '{}' (must be one of ['cloud', 'local'])",
                mode.py_str()
            ));
        }

        let integrations = &self.integrations.0;
        if le(
            "integrations.markitdown_max_file_size_mb",
            integrations.get("markitdown_max_file_size_mb"),
            0.0,
        )? {
            errors.push("markitdown_max_file_size_mb must be > 0".into());
        }
        if le(
            "integrations.markitdown_max_files_per_request",
            integrations.get("markitdown_max_files_per_request"),
            0.0,
        )? {
            errors.push("markitdown_max_files_per_request must be > 0".into());
        }
        let engine = integrations.get("markitdown_pdf_processing_engine");
        let engine_text = if engine.truthy() {
            engine.py_str()
        } else {
            String::new()
        };
        if engine_text.trim().is_empty() {
            errors.push("markitdown_pdf_processing_engine must not be empty".into());
        }
        if !matches!(
            integrations.get("splash_kv_format").as_str(),
            Some("bf16" | "int8" | "nvfp4")
        ) {
            errors.push("splash_kv_format must be one of ['bf16', 'int8', 'nvfp4']".into());
        }
        if !matches!(
            integrations.get("splash_activations").as_str(),
            Some("auto" | "bf16")
        ) {
            errors.push("splash_activations must be one of ['auto', 'bf16']".into());
        }
        let optional = |key: &str| Some(integrations.get(key)).filter(|v| **v != Value::Null);
        if let Some(v) = optional("splash_max_memory_gb")
            && le("integrations.splash_max_memory_gb", v, 0.0)?
        {
            errors.push("splash_max_memory_gb must be > 0".into());
        }
        if let Some(v) = optional("splash_ssd_cache_gb")
            && lt("integrations.splash_ssd_cache_gb", v, 0.0)?
        {
            errors.push("splash_ssd_cache_gb must be >= 0".into());
        }
        if let Some(v) = optional("splash_sparse_kv_memory_gb")
            && le("integrations.splash_sparse_kv_memory_gb", v, 0.0)?
        {
            errors.push("splash_sparse_kv_memory_gb must be > 0".into());
        }
        if let Some(v) = optional("splash_max_concurrent_requests")
            && !in_range("integrations.splash_max_concurrent_requests", v, 1.0, 8.0)?
        {
            errors.push("splash_max_concurrent_requests must be between 1 and 8".into());
        }

        require_http(
            &mut errors,
            "huggingface endpoint",
            self.huggingface.0.get("endpoint"),
            true,
        )?;
        require_http(
            &mut errors,
            "modelscope endpoint",
            self.modelscope.0.get("endpoint"),
            true,
        )?;
        require_http(
            &mut errors,
            "http_proxy",
            self.network.0.get("http_proxy"),
            true,
        )?;
        require_http(
            &mut errors,
            "https_proxy",
            self.network.0.get("https_proxy"),
            true,
        )?;
        Ok(errors)
    }
}
```

Replace `native/crates/omlx-config/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod net;
pub mod pyconv;
pub mod pyjson;
pub mod sections;
pub mod settings;
pub mod validate;

pub use error::ConfigError;
pub use settings::{Loaded, Settings};
```

- [ ] **Step 4: Run the tests and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test golden_files`
Expected: `test files_serialize_like_python ... ok`, `test files_validate_like_python ... ok`, `test result: ok. 2 passed` (128 files, 2 corrupt, 54 with validation errors).
If one validate message differs, compare against the exact f-string in `omlx/settings.py` `validate()`; the TLS case in the goldens is a missing file, `[Errno 2] No such file or directory`.
Run: `cd native && cargo fmt -p omlx-config --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-config
git commit -m "feat(omlx-config): load, serialize and validate settings.json like GlobalSettings" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 5: omlx-config save, quarantine and patch operations

**Model:** sonnet
**Chain:** config
**Depends on:** 4

**Files:**
- Create: `native/crates/omlx-config/src/store.rs`
- Modify: `native/crates/omlx-config/src/lib.rs`
- Test: `native/crates/omlx-config/tests/golden_store.rs`, `native/crates/omlx-config/tests/store.rs`

**Interfaces:**
- Consumes: `Settings`, `Loaded`, `pyjson`, `ConfigError::{io, value}` (Tasks 2-4); `files.jsonl` (`saved`) and `patches.jsonl` (Task 1).
- Produces (`omlx_config::store`):
  - `pub const SETTINGS_FILE: &str = "settings.json"`;
  - `pub fn resolve_path(text: &str) -> PathBuf` (`Path(text).expanduser().resolve()`, non-strict);
  - `Settings::log_dir(&self, base: &Path) -> PathBuf`, `Settings::ssd_cache_dir(&self, base: &Path) -> PathBuf`, `Settings::model_dirs(&self, base: &Path) -> Vec<PathBuf>`;
  - `Settings::ensure_directories(&mut self, base: &Path) -> Result<Option<PathBuf>, ConfigError>` (mkdir base and log dir, fatal; mkdir cache dir, fatal only for the default `base/cache`, otherwise returned as the unavailable dir; mkdir model dirs ignoring failures; then `model_dirs` = resolved strings and `model_dir` = null);
  - `Settings::save(&mut self, base: &Path) -> Result<(), ConfigError>`;
  - `pub fn write_document(base: &Path, document: &Value) -> Result<(), ConfigError>` (`settings.json.<pid>.tmp`, `O_WRONLY|O_CREAT|O_TRUNC` mode 0600, write, fsync, rename; temp removed on failure);
  - `pub fn quarantine_name(unix_seconds: i64) -> String` (`settings.json.corrupt-YYYYmmdd-HHMMSS`, UTC);
  - `pub fn load(base: &Path) -> Result<Settings, ConfigError>` (missing file gives defaults; non-JSON is renamed to its quarantine name and gives defaults);
  - `pub fn ensure_inference_auth_setting(base: &Path) -> Result<(), ConfigError>`, `pub fn save_setting(base: &Path, section: &str, key: &str, value: Value) -> Result<(), ConfigError>` (patch the raw file, keep unknown keys and key order; the first leaves the file untouched when the key exists).

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-config/tests/golden_store.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_config::pyjson::{self, Value};

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/settings"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| pyjson::parse(line).unwrap())
        .collect()
}

fn field<'a>(case: &'a Value, key: &str) -> Option<&'a Value> {
    case.as_dict().unwrap().get(key)
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    field(case, key).and_then(Value::as_str).unwrap()
}

const BASE_TOKEN: &str = "{BASE}";

#[test]
fn files_save_like_python() {
    let cases = cases("files.jsonl");
    let mut compared = 0;
    for case in &cases {
        let Some(Value::Str(want)) = field(case, "saved") else {
            continue;
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        let base_text = base.to_str().unwrap();
        std::fs::write(
            base.join("settings.json"),
            text(case, "input").replace(BASE_TOKEN, base_text),
        )
        .unwrap();
        let mut settings = omlx_config::store::load(&base).unwrap();
        settings.save(&base).unwrap();
        let got = std::fs::read_to_string(base.join("settings.json"))
            .unwrap()
            .replace(base_text, BASE_TOKEN);
        assert_eq!(&got, want, "input {}", text(case, "input"));
        compared += 1;
    }
    assert_eq!(compared, 125);
}

#[test]
fn patches_like_python() {
    let cases = cases("patches.jsonl");
    assert_eq!(cases.len(), 6);
    for case in &cases {
        let tmp = tempfile::tempdir().unwrap();
        if let Some(Value::Str(before)) = field(case, "before") {
            std::fs::write(tmp.path().join("settings.json"), before).unwrap();
        }
        match text(case, "op") {
            "ensure_inference_auth_setting" => {
                omlx_config::store::ensure_inference_auth_setting(tmp.path()).unwrap()
            }
            _ => omlx_config::store::save_setting(
                tmp.path(),
                "integrations",
                "latest_transformers_enabled",
                Value::Bool(false),
            )
            .unwrap(),
        }
        let got = std::fs::read_to_string(tmp.path().join("settings.json")).unwrap();
        assert_eq!(&got, text(case, "after"));
    }
}
```

Create `native/crates/omlx-config/tests/store.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use std::os::unix::fs::PermissionsExt as _;

use omlx_config::Settings;
use omlx_config::pyjson::Value;
use omlx_config::store::{self, quarantine_name};

#[test]
fn quarantine_names_use_utc_calendar() {
    assert_eq!(quarantine_name(0), "settings.json.corrupt-19700101-000000");
    assert_eq!(
        quarantine_name(951_782_400),
        "settings.json.corrupt-20000229-000000"
    );
    assert_eq!(
        quarantine_name(1_700_000_000),
        "settings.json.corrupt-20231114-221320"
    );
    assert_eq!(
        quarantine_name(4_102_444_799),
        "settings.json.corrupt-20991231-235959"
    );
}

#[test]
fn save_writes_mode_0600_and_leaves_no_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    Settings::default().save(&base).unwrap();
    let mode = std::fs::metadata(base.join("settings.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let mut names: Vec<String> = std::fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["cache", "logs", "models", "settings.json"]);
}

#[test]
fn failed_write_removes_temp_file_and_keeps_old_document() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("settings.json");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), "x").unwrap();
    assert!(store::save_setting(tmp.path(), "ui", "language", Value::Str("de".into())).is_err());
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["settings.json"]);
}

#[test]
fn corrupt_file_is_renamed_and_defaults_are_used() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("settings.json"), "{not json").unwrap();
    let settings = store::load(tmp.path()).unwrap();
    assert_eq!(settings, Settings::default());
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with("settings.json.corrupt-"), "{names:?}");
    assert_eq!(
        names[0].len(),
        "settings.json.corrupt-YYYYmmdd-HHMMSS".len()
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(&names[0])).unwrap(),
        "{not json"
    );
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config --test golden_store --test store`
Expected: compile failure `error[E0433]: cannot find `store` in `omlx_config``.

- [ ] **Step 3: Implement**

Create `native/crates/omlx-config/src/store.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Reading and writing `settings.json` under a base directory.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::ConfigError;
use crate::pyjson::{self, Map, Value};
use crate::settings::{Loaded, Settings};

/// File name of the settings document inside the base directory.
pub const SETTINGS_FILE: &str = "settings.json";

/// `Path(text).expanduser().resolve()` with `strict=False`.
pub fn resolve_path(text: &str) -> PathBuf {
    let expanded = match (text.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(format!("{}{rest}", home.to_string_lossy()))
        }
        _ => PathBuf::from(text),
    };
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .unwrap_or(expanded)
    };
    let mut out = PathBuf::from("/");
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                let candidate = out.join(name);
                out = fs::canonicalize(&candidate).unwrap_or(candidate);
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

fn dir_setting(value: &Value) -> Option<PathBuf> {
    value.truthy().then(|| resolve_path(&value.py_str()))
}

impl Settings {
    /// `LoggingSettings.get_log_dir`.
    pub fn log_dir(&self, base: &Path) -> PathBuf {
        dir_setting(self.logging.0.get("log_dir")).unwrap_or_else(|| base.join("logs"))
    }

    /// `CacheSettings.get_ssd_cache_dir`.
    pub fn ssd_cache_dir(&self, base: &Path) -> PathBuf {
        dir_setting(&self.cache.ssd_cache_dir).unwrap_or_else(|| base.join("cache"))
    }

    /// `ModelSettings.get_model_dirs`.
    pub fn model_dirs(&self, base: &Path) -> Vec<PathBuf> {
        if let Value::List(dirs) = &self.model.model_dirs
            && !dirs.is_empty()
        {
            return dirs.iter().map(|d| resolve_path(&d.py_str())).collect();
        }
        match dir_setting(&self.model.model_dir) {
            Some(dir) => vec![dir],
            None => vec![base.join("models")],
        }
    }

    /// `GlobalSettings.ensure_directories`. Returns the SSD cache directory when
    /// it is not the default one and cannot be created.
    pub fn ensure_directories(&mut self, base: &Path) -> Result<Option<PathBuf>, ConfigError> {
        for dir in [base.to_path_buf(), self.log_dir(base)] {
            fs::create_dir_all(&dir).map_err(|e| ConfigError::io(&dir, e))?;
        }
        let cache_dir = self.ssd_cache_dir(base);
        let mut unavailable = None;
        if let Err(err) = fs::create_dir_all(&cache_dir) {
            if cache_dir == base.join("cache") {
                return Err(ConfigError::io(&cache_dir, err));
            }
            unavailable = Some(cache_dir);
        }
        let dirs = self.model_dirs(base);
        for dir in &dirs {
            let _ = fs::create_dir_all(dir);
        }
        self.model.model_dirs = Value::List(
            dirs.iter()
                .map(|d| Value::Str(d.to_string_lossy().into_owned()))
                .collect(),
        );
        self.model.model_dir = Value::Null;
        Ok(unavailable)
    }

    /// `GlobalSettings.save`.
    pub fn save(&mut self, base: &Path) -> Result<(), ConfigError> {
        self.ensure_directories(base)?;
        write_document(base, &self.to_value()?)
    }
}

/// `GlobalSettings._save_data`: `json.dump(indent=2)` into
/// `settings.json.<pid>.tmp` with mode 0600, fsync, then rename over the file.
pub fn write_document(base: &Path, document: &Value) -> Result<(), ConfigError> {
    let target = base.join(SETTINGS_FILE);
    let temp = base.join(format!("{SETTINGS_FILE}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(pyjson::dumps_indent2(document).as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp, &target)
    })();
    result.map_err(|err| {
        let _ = fs::remove_file(&temp);
        ConfigError::io(&target, err)
    })
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// `settings.json.corrupt-YYYYmmdd-HHMMSS` for a time in seconds since the epoch (UTC).
pub fn quarantine_name(unix_seconds: i64) -> String {
    let (days, secs) = (
        unix_seconds.div_euclid(86_400),
        unix_seconds.rem_euclid(86_400),
    );
    let (y, m, d) = civil_from_days(days);
    format!(
        "{SETTINGS_FILE}.corrupt-{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// `GlobalSettings.load`: defaults when the file is missing; a file that is not
/// JSON is renamed to its quarantine name and the defaults are used.
pub fn load(base: &Path) -> Result<Settings, ConfigError> {
    let path = base.join(SETTINGS_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(err) => return Err(ConfigError::io(&path, err)),
    };
    match Settings::load_text(&text)? {
        Loaded::Parsed(settings) => Ok(settings),
        Loaded::Corrupt(settings) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let backup = base.join(quarantine_name(now));
            fs::rename(&path, &backup).map_err(|e| ConfigError::io(&backup, e))?;
            Ok(settings)
        }
    }
}

fn read_document(base: &Path) -> Result<Map, ConfigError> {
    let path = base.join(SETTINGS_FILE);
    if !path.exists() {
        return Ok(Map::new());
    }
    match pyjson::parse(&fs::read_to_string(&path).map_err(|e| ConfigError::io(&path, e))?)? {
        Value::Dict(map) => Ok(map),
        other => Err(ConfigError::value(
            SETTINGS_FILE,
            format!("'{}' object is not a mapping", other.type_name()),
        )),
    }
}

fn section_mut<'a>(root: &'a mut Map, section: &str) -> Result<&'a mut Map, ConfigError> {
    match root
        .entry(section.to_string())
        .or_insert_with(|| Value::Dict(Map::new()))
    {
        Value::Dict(map) => Ok(map),
        other => Err(ConfigError::value(
            section,
            format!("'{}' object is not a mapping", other.type_name()),
        )),
    }
}

/// `GlobalSettings.ensure_inference_auth_setting`: adds
/// `auth.allow_unauthenticated_inference = false` when the key is absent.
pub fn ensure_inference_auth_setting(base: &Path) -> Result<(), ConfigError> {
    let mut root = read_document(base)?;
    let auth = section_mut(&mut root, "auth")?;
    if auth.contains_key("allow_unauthenticated_inference") {
        return Ok(());
    }
    auth.insert("allow_unauthenticated_inference".into(), Value::Bool(false));
    fs::create_dir_all(base).map_err(|e| ConfigError::io(base, e))?;
    write_document(base, &Value::Dict(root))
}

/// `GlobalSettings.save_setting` on the file: sets one key and keeps the rest.
pub fn save_setting(
    base: &Path,
    section: &str,
    key: &str,
    value: Value,
) -> Result<(), ConfigError> {
    let mut root = read_document(base)?;
    section_mut(&mut root, section)?.insert(key.to_string(), value);
    write_document(base, &Value::Dict(root))
}
```

Replace `native/crates/omlx-config/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `settings.json` read, validated and written exactly as `omlx/settings.py` does.

pub mod error;
pub mod net;
pub mod pyconv;
pub mod pyjson;
pub mod sections;
pub mod settings;
pub mod store;
pub mod validate;

pub use error::ConfigError;
pub use settings::{Loaded, Settings};
```

- [ ] **Step 4: Run the whole crate and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config`
Expected: every binary ends `test result: ok`; `golden_store` shows `test files_save_like_python ... ok` and `test patches_like_python ... ok` (125 saved documents, 6 patches); `store` shows `test result: ok. 4 passed`.
Run: `cd native && cargo fmt -p omlx-config --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-config
git commit -m "feat(omlx-config): atomic save, corrupt-file quarantine and raw-file patches" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 6: session token and API key goldens extractor

**Model:** haiku
**Chain:** auth
**Depends on:** none

**Files:**
- Create: `tests/conformance/extract/session_tokens.py`
- Create: `tests/conformance/test_extract_session_tokens.py`
- Create (generated): `tests/conformance/goldens/unit/session_tokens/sign.jsonl`, `verify.jsonl`, `api_keys.jsonl`

**Interfaces:**
- Consumes: `omlx.admin.auth` (`init_auth`, `create_session_token`, `verify_session_token`, `_serializer`, `compare_keys`, `verify_api_key`, `verify_any_api_key`, `fingerprint_key`, `validate_api_key`); `itsdangerous.timed.time.time` is patched to `ts + 0.5`.
- Produces: `session_tokens.main(argv: list[str] | None = None) -> int`; CLI `python -m tests.conformance.extract.session_tokens [--out DIR]`. Goldens:
  - `sign.jsonl`: 48 rows `{"key", "ts", "remember", "token"}` (4 secret keys x 6 timestamps x remember).
  - `verify.jsonl`: 315 rows `{"key", "kind", "token", "now", "max_age", "valid"}`; `valid` is `true` in 124, `false` in 175, `null` in 16 rows that also carry `"python_error": "AttributeError"` (non-dict payloads).
  - `api_keys.jsonl`: 110 rows: 19 `validate` `{"key", "valid", "message"}`, 19 `fingerprint` `{"key", "fingerprint"}`, 57 `verify` `{"provided", "expected", "compare", "verify"}`, 15 `verify_any` `{"provided", "main", "sub_keys", "result"}`.

- [ ] **Step 1: Write the failing golden test**

Create `tests/conformance/test_extract_session_tokens.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The committed session_tokens goldens are what the extractor produces today."""

from pathlib import Path

from tests.conformance.extract import session_tokens

GOLDENS = Path(__file__).parent / "goldens" / "unit" / "session_tokens"


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    assert session_tokens.main(["--out", str(tmp_path)]) == 0
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name
```

- [ ] **Step 2: Run it and see it fail**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_session_tokens.py`
Expected: `1 error`, with `E   ImportError: cannot import name 'session_tokens' from 'tests.conformance.extract' (unknown location)`.

- [ ] **Step 3: Write the extractor**

Create `tests/conformance/extract/session_tokens.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Record admin session token and API key goldens from omlx.admin.auth.

Run from the repository root:

    python -m tests.conformance.extract.session_tokens [--out DIR]
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_OUT = REPO_ROOT / "tests" / "conformance" / "goldens" / "unit" / "session_tokens"

SECRET_KEYS = (
    "0" * 64,
    "e7479d23ca281a474e1a9e3f07ba6d588542e4af0acf34d38ca56f0d8323f190",
    "omlx-golden-secret",
    "ключ-é",
)
TIMESTAMPS = (1, 255, 256, 65536, 1_700_000_000, 4_294_967_296)
NOW_OFFSETS = (-1, 0, 3600, 3601, 86400, 86401, 2_592_000, 2_592_001)
MAX_AGES = (86400, 3600)
VERIFY_TS = 1_700_000_000
PAYLOAD_VARIANTS = (
    {"admin": True},
    {"admin": True, "remember": 1},
    {"admin": True, "remember": "yes"},
    {"admin": True, "remember": 0},
    {"admin": True, "remember": None},
    {"admin": False, "remember": True},
    {"admin": 1, "remember": False},
    {"remember": True},
    [1, 2],
    "admin",
)
API_KEYS = (
    "", "abc", "abcd", "sk-golden-123", "ab cd", "ab\tcd", "abcd\n", "abc\x00",
    "abc\x7f", "abcd\x1c", "abcd\x85", "abcd\xa0", "abcd\xad", "abcd\u200b",
    "abcd\u2028", "abcd\u3000", "café", "éééé", "key\U0001f600",
)


def _auth():
    os.environ.pop("OMLX_SECRET_KEY", None)
    from omlx.admin import auth

    return auth


def _at(timestamp: float):
    return mock.patch("itsdangerous.timed.time.time", return_value=timestamp)


def sign_cases() -> list[dict]:
    auth = _auth()
    cases = []
    for key in SECRET_KEYS:
        auth.init_auth(key)
        for ts in TIMESTAMPS:
            for remember in (False, True):
                with _at(ts + 0.5):
                    token = auth.create_session_token(remember=remember)
                cases.append({"key": key, "ts": ts, "remember": remember, "token": token})
    return cases


def _mutations(token: str) -> list[tuple[str, str]]:
    payload, ts, sig = token.split(".")
    flip = {"A": "B", "B": "A"}
    out = [
        ("flip_payload", payload[:-1] + ("A" if payload[-1] != "A" else "B") + "." + ts + "." + sig),
        ("flip_timestamp", payload + "." + ts[:-1] + ("A" if ts[-1] != "A" else "B") + "." + sig),
        ("flip_signature", payload + "." + ts + "." + sig[:-1] + flip.get(sig[-1], "A")),
        ("drop_signature", payload + "." + ts),
        ("drop_timestamp", payload + "." + sig),
        ("extra_segment", token + ".x"),
        ("padded_signature", token + "=="),
        ("signature_noise", payload + "." + ts + "." + sig[:5] + "!" + sig[5:]),
        ("standard_alphabet", token.replace("-", "+").replace("_", "/")),
        ("non_ascii_in_signature", payload + "." + ts + "." + sig[:3] + "é" + sig[3:]),
        ("truncated", token[: len(token) // 2]),
        ("empty", ""),
        ("no_separator", "invalid_token"),
    ]
    return out


def verify_cases() -> list[dict]:
    auth = _auth()
    cases = []

    def record(kind: str, key: str, token: str, now: int, max_age: int) -> None:
        case = {"kind": kind, "key": key, "token": token, "now": now, "max_age": max_age}
        with _at(now + 0.5):
            try:
                case["valid"] = auth.verify_session_token(token, max_age=max_age)
            except Exception as exc:  # noqa: BLE001 - the error class is the recorded result
                case["valid"] = None
                case["python_error"] = type(exc).__name__
        cases.append(case)

    for key in SECRET_KEYS:
        auth.init_auth(key)
        for remember in (False, True):
            with _at(VERIFY_TS + 0.5):
                token = auth.create_session_token(remember=remember)
            for offset in NOW_OFFSETS:
                for max_age in MAX_AGES:
                    record("session" if not remember else "remember", key, token, VERIFY_TS + offset, max_age)
            for name, mutated in _mutations(token):
                record(name, key, mutated, VERIFY_TS, 86400)
        for payload in PAYLOAD_VARIANTS:
            with _at(VERIFY_TS + 0.5):
                token = auth._serializer.dumps(payload)
            for offset in (0, 86401):
                record("payload:" + json.dumps(payload), key, token, VERIFY_TS + offset, 86400)
    auth.init_auth(SECRET_KEYS[0])
    with _at(VERIFY_TS + 0.5):
        foreign = auth.create_session_token()
    for key in SECRET_KEYS[1:]:
        auth.init_auth(key)
        record("wrong_key", key, foreign, VERIFY_TS, 86400)
    return cases


def api_key_cases() -> list[dict]:
    auth = _auth()
    cases = []
    for key in API_KEYS:
        valid, message = auth.validate_api_key(key)
        cases.append({"op": "validate", "key": key, "valid": valid, "message": message})
        cases.append({"op": "fingerprint", "key": key, "fingerprint": auth.fingerprint_key(key)})
    for provided in API_KEYS:
        for expected in ("sk-golden-123", "café", ""):
            cases.append({
                "op": "verify",
                "provided": provided,
                "expected": expected,
                "compare": auth.compare_keys(provided, expected),
                "verify": auth.verify_api_key(provided, expected),
            })
    subs = [mock.Mock(key="sub-one"), mock.Mock(key=""), mock.Mock(key="café")]
    for provided in ("sk-golden-123", "sub-one", "café", "", "nope"):
        for main in ("sk-golden-123", "", None):
            cases.append({
                "op": "verify_any",
                "provided": provided,
                "main": main,
                "sub_keys": [s.key for s in subs],
                "result": auth.verify_any_api_key(provided, main, subs),
            })
    return cases


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, sort_keys=True, ensure_ascii=False) + "\n")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args(argv)
    write_jsonl(args.out / "sign.jsonl", sign_cases())
    write_jsonl(args.out / "verify.jsonl", verify_cases())
    write_jsonl(args.out / "api_keys.jsonl", api_key_cases())
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 4: Generate the goldens and check their shape**

Run: `python -m tests.conformance.extract.session_tokens && wc -l tests/conformance/goldens/unit/session_tokens/*.jsonl && head -c 150 tests/conformance/goldens/unit/session_tokens/sign.jsonl`
Expected:
```
   110 tests/conformance/goldens/unit/session_tokens/api_keys.jsonl
    48 tests/conformance/goldens/unit/session_tokens/sign.jsonl
   315 tests/conformance/goldens/unit/session_tokens/verify.jsonl
   473 total
{"key": "0000000000000000000000000000000000000000000000000000000000000000", "remember": false, "token": "eyJhZG1pbiI6dHJ1ZSwicmVtZW1iZXIiOmZhbHNlfQ.AQ.bhNprB
```
Reference digests (`sha256sum | cut -c1-16`): api_keys `b5e60e50c52dd909`, sign `33151fee35f817f1`, verify `17e5587627ddffa3`.

- [ ] **Step 5: Run the golden test**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_session_tokens.py`
Expected: `1 passed`.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/extract/session_tokens.py tests/conformance/test_extract_session_tokens.py tests/conformance/goldens/unit/session_tokens
git commit -m "test(conformance): admin session token and API key goldens" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 7: omlx-auth session tokens and API keys

**Model:** sonnet
**Chain:** auth
**Depends on:** 6

**Files:**
- Create: `native/crates/omlx-auth/src/b64.rs`, `native/crates/omlx-auth/src/session.rs`, `native/crates/omlx-auth/src/api_key.rs`
- Modify: `native/crates/omlx-auth/src/lib.rs`
- Create: `native/crates/omlx-auth/examples/session_token.rs`
- Test: `native/crates/omlx-auth/tests/golden_session_tokens.rs`, `native/crates/omlx-auth/tests/session_edges.rs`

**Interfaces:**
- Consumes: goldens from Task 6. Manifest dependencies already present (base64, hmac, sha1, sha2, subtle, serde_json, thiserror); do not edit `Cargo.toml`.
- Produces:
  - `b64::encode(&[u8]) -> String`, `b64::decode(&str) -> Option<Vec<u8>>` (CPython non-strict `a2b_base64` after itsdangerous padding; matched Python on 20,000 fuzz inputs).
  - `pub const SESSION_COOKIE_NAME: &str = "omlx_admin_session"`, `pub const SESSION_MAX_AGE: u64 = 86_400`, `pub const REMEMBER_ME_MAX_AGE: u64 = 2_592_000`.
  - `pub enum SessionError { BadSignature(&'static str), Expired { age: i64, max_age: u64 }, Payload }` (derives `Debug, Clone, PartialEq, Eq`).
  - `pub struct SessionSigner` with `new(secret_key: &str) -> Self`, `sign(&self, payload: &str, now: u64) -> String`, `sign_value(&self, value: &str) -> String`, `create_session_token(&self, remember: bool, now: u64) -> String`, `loads(&self, token: &str, max_age: Option<u64>, now: u64) -> Result<serde_json::Value, SessionError>`, `verify(&self, token: &str, max_age: u64, now: u64) -> Result<(), SessionError>`, `verify_session_token(&self, token: &str, max_age: u64, now: u64) -> bool`. Where Python raises (non-dict payload) the bool is `false`; compressed (`.`-prefixed) payloads are rejected.
  - `compare_keys(&str, &str) -> bool`, `verify_api_key(&str, &str) -> bool`, `verify_any_api_key<'a>(&str, Option<&str>, impl IntoIterator<Item = &'a str>) -> bool`, `fingerprint_key(&str) -> String`, `validate_api_key(&str) -> Result<(), &'static str>`.
  - Example binary `session_token`: `session_token sign SECRET REMEMBER NOW` prints a token; `session_token verify SECRET TOKEN MAX_AGE NOW` prints `true` or `false` (used by Task 10 for E6).

- [ ] **Step 1: Write the failing tests**

Create `native/crates/omlx-auth/tests/golden_session_tokens.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_auth::{
    SessionSigner, compare_keys, fingerprint_key, validate_api_key, verify_any_api_key,
    verify_api_key,
};
use serde_json::Value;

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/session_tokens"
);

fn cases(file: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{GOLDENS}/{file}")).unwrap();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn s(case: &Value, key: &str) -> String {
    case[key].as_str().unwrap().to_string()
}

#[test]
fn signs_like_itsdangerous() {
    let cases = cases("sign.jsonl");
    assert_eq!(cases.len(), 48);
    for case in &cases {
        let signer = SessionSigner::new(&s(case, "key"));
        let token = signer.create_session_token(
            case["remember"].as_bool().unwrap(),
            case["ts"].as_u64().unwrap(),
        );
        assert_eq!(token, s(case, "token"));
    }
}

#[test]
fn verifies_like_python() {
    let cases = cases("verify.jsonl");
    assert_eq!(cases.len(), 315);
    let (mut accepted, mut raised) = (0, 0);
    for case in &cases {
        let signer = SessionSigner::new(&s(case, "key"));
        let got = signer.verify_session_token(
            &s(case, "token"),
            case["max_age"].as_u64().unwrap(),
            case["now"].as_u64().unwrap(),
        );
        let want = match &case["valid"] {
            Value::Bool(b) => *b,
            _ => {
                raised += 1;
                false
            }
        };
        accepted += usize::from(got);
        assert_eq!(got, want, "{case}");
    }
    assert_eq!((accepted, raised), (124, 16));
}

#[test]
fn api_keys_like_python() {
    let cases = cases("api_keys.jsonl");
    assert_eq!(cases.len(), 110);
    for case in &cases {
        match case["op"].as_str().unwrap() {
            "validate" => {
                let got = validate_api_key(&s(case, "key"));
                assert_eq!(got.is_ok(), case["valid"].as_bool().unwrap(), "{case}");
                assert_eq!(got.err().unwrap_or(""), s(case, "message"), "{case}");
            }
            "fingerprint" => assert_eq!(fingerprint_key(&s(case, "key")), s(case, "fingerprint")),
            "verify" => {
                let (p, e) = (s(case, "provided"), s(case, "expected"));
                assert_eq!(
                    compare_keys(&p, &e),
                    case["compare"].as_bool().unwrap(),
                    "{case}"
                );
                assert_eq!(
                    verify_api_key(&p, &e),
                    case["verify"].as_bool().unwrap(),
                    "{case}"
                );
            }
            _ => {
                let subs: Vec<String> = case["sub_keys"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|k| k.as_str().unwrap().to_string())
                    .collect();
                let got = verify_any_api_key(
                    &s(case, "provided"),
                    case["main"].as_str(),
                    subs.iter().map(String::as_str),
                );
                assert_eq!(got, case["result"].as_bool().unwrap(), "{case}");
            }
        }
    }
}
```

Create `native/crates/omlx-auth/tests/session_edges.rs` (the two `known_python_tokens` values were produced by `omlx.admin.auth` with secret `k` at `time.time() == 1.5`):

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_auth::{SessionError, SessionSigner, b64};

#[test]
fn oversized_timestamp_is_bad_signature_not_overflow() {
    let signer = SessionSigner::new("k");
    let payload = b64::encode(br#"{"admin":true,"remember":false}"#);
    let ts = b64::encode(&[1u8; 9]);
    let token = signer.sign_value(&format!("{payload}.{ts}"));
    assert_eq!(
        signer.loads(&token, Some(10), 0),
        Err(SessionError::BadSignature("timestamp"))
    );
    assert!(!signer.verify_session_token(&token, 86_400, u64::MAX));
}

#[test]
fn future_and_max_timestamps_are_expired() {
    let signer = SessionSigner::new("k");
    let token = signer.create_session_token(false, u64::MAX);
    assert_eq!(
        signer.verify(&token, 86_400, 0),
        Err(SessionError::Expired {
            age: i64::MIN,
            max_age: 86_400
        })
    );
    let token = signer.create_session_token(false, 101);
    assert_eq!(
        signer.verify(&token, 86_400, 100),
        Err(SessionError::Expired {
            age: -1,
            max_age: 86_400
        })
    );
}

#[test]
fn known_python_tokens() {
    let signer = SessionSigner::new("k");
    assert_eq!(
        signer.create_session_token(false, 1),
        "eyJhZG1pbiI6dHJ1ZSwicmVtZW1iZXIiOmZhbHNlfQ.AQ.py-m9D-HVW9e44M8TnQQfWbeXZA"
    );
    assert_eq!(
        signer.create_session_token(true, 1),
        "eyJhZG1pbiI6dHJ1ZSwicmVtZW1iZXIiOnRydWV9.AQ.lb10rvPFVfSddgeBsoaI_ngpqRU"
    );
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-auth`
Expected: compile failure `error[E0432]: unresolved imports `omlx_auth::SessionSigner`, ...`.

- [ ] **Step 3: Implement**

Replace `native/crates/omlx-auth/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! API keys and admin session tokens.

pub mod api_key;
pub mod b64;
pub mod session;

pub use api_key::{
    compare_keys, fingerprint_key, validate_api_key, verify_any_api_key, verify_api_key,
};
pub use session::{
    REMEMBER_ME_MAX_AGE, SESSION_COOKIE_NAME, SESSION_MAX_AGE, SessionError, SessionSigner,
};
```

Create `native/crates/omlx-auth/src/b64.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The URL-safe base64 of `itsdangerous.encoding`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// `itsdangerous.encoding.base64_encode`: URL-safe alphabet, no padding.
pub fn encode(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

fn sextet(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

/// `itsdangerous.encoding.base64_decode`, which pads the text and hands it to
/// CPython's non-strict `a2b_base64`: non-ASCII characters are dropped,
/// other characters outside the alphabet are skipped, and `=` ends the data
/// once it completes a group. `None` where Python raises `BadData`.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = text.bytes().filter(u8::is_ascii).collect();
    bytes.resize(bytes.len() + (4 - bytes.len() % 4) % 4, b'=');
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let (mut quad, mut left, mut pads) = (0u8, 0u8, 0u8);
    for c in bytes {
        if c == b'=' {
            if quad >= 2 {
                pads += 1;
                if quad + pads >= 4 {
                    return Some(out);
                }
            }
            continue;
        }
        let Some(v) = sextet(c) else { continue };
        pads = 0;
        match quad {
            0 => {
                quad = 1;
                left = v;
            }
            1 => {
                quad = 2;
                out.push((left << 2) | (v >> 4));
                left = v & 0x0f;
            }
            2 => {
                quad = 3;
                out.push((left << 4) | (v >> 2));
                left = v & 0x03;
            }
            _ => {
                quad = 0;
                out.push((left << 6) | v);
                left = 0;
            }
        }
    }
    (quad == 0).then_some(out)
}
```

Create `native/crates/omlx-auth/src/session.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! Admin session tokens compatible with `itsdangerous.URLSafeTimedSerializer`
//! as `omlx/admin/auth.py` uses it.

use hmac::{Hmac, KeyInit, Mac};
use sha1::{Digest, Sha1};
use subtle::ConstantTimeEq as _;

use crate::b64;

/// Name of the admin session cookie.
pub const SESSION_COOKIE_NAME: &str = "omlx_admin_session";
/// Lifetime of a session token without "remember me", in seconds.
pub const SESSION_MAX_AGE: u64 = 86_400;
/// Lifetime of a "remember me" session token, in seconds.
pub const REMEMBER_ME_MAX_AGE: u64 = 2_592_000;

/// Why a token was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// The token is malformed or its signature does not match (`BadSignature`).
    #[error("bad signature: {0}")]
    BadSignature(&'static str),
    /// The signature matches but the token is older than allowed or from the future.
    #[error("signature age {age} > {max_age} seconds")]
    Expired { age: i64, max_age: u64 },
    /// The payload is valid JSON that `verify_session_token` cannot read.
    #[error("payload is not a JSON object")]
    Payload,
}

/// Signs and checks admin session tokens with one secret key.
#[derive(Clone)]
pub struct SessionSigner {
    key: [u8; 20],
}

impl std::fmt::Debug for SessionSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionSigner { .. }")
    }
}

impl SessionSigner {
    /// `URLSafeTimedSerializer(secret_key)`: the signing key is
    /// `sha1(b"itsdangerous" + b"signer" + secret)`.
    pub fn new(secret_key: &str) -> Self {
        let mut hasher = Sha1::new();
        hasher.update(b"itsdangerous");
        hasher.update(b"signer");
        hasher.update(secret_key.as_bytes());
        Self {
            key: hasher.finalize().into(),
        }
    }

    fn mac(&self, value: &[u8]) -> [u8; 20] {
        let mut block = [0u8; 64];
        block[..20].copy_from_slice(&self.key);
        let mut mac = <Hmac<Sha1> as KeyInit>::new(&block.into());
        mac.update(value);
        mac.finalize().into_bytes().into()
    }

    /// Signs `payload` (compact JSON) at `now` seconds since the epoch.
    pub fn sign(&self, payload: &str, now: u64) -> String {
        let ts = now.to_be_bytes();
        let first = ts.iter().position(|b| *b != 0).unwrap_or(ts.len());
        let mut value = b64::encode(payload.as_bytes());
        value.push('.');
        value.push_str(&b64::encode(&ts[first..]));
        self.sign_value(&value)
    }

    /// Appends `.` and the signature of `value`.
    pub fn sign_value(&self, value: &str) -> String {
        format!("{value}.{}", b64::encode(&self.mac(value.as_bytes())))
    }

    /// `create_session_token(remember)` at `now` seconds since the epoch.
    pub fn create_session_token(&self, remember: bool, now: u64) -> String {
        self.sign(&format!("{{\"admin\":true,\"remember\":{remember}}}"), now)
    }

    /// `URLSafeTimedSerializer.loads(token, max_age)` at `now`; returns the payload.
    pub fn loads(
        &self,
        token: &str,
        max_age: Option<u64>,
        now: u64,
    ) -> Result<serde_json::Value, SessionError> {
        let (value, signature) = token
            .rsplit_once('.')
            .ok_or(SessionError::BadSignature("no separator"))?;
        let signature =
            b64::decode(signature).ok_or(SessionError::BadSignature("signature encoding"))?;
        if !bool::from(self.mac(value.as_bytes()).ct_eq(signature.as_slice())) {
            return Err(SessionError::BadSignature("signature mismatch"));
        }
        let (payload, ts) = value
            .rsplit_once('.')
            .ok_or(SessionError::BadSignature("timestamp missing"))?;
        let ts = b64::decode(ts)
            .filter(|b| b.len() <= 8)
            .ok_or(SessionError::BadSignature("timestamp"))?;
        let ts = ts.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
        if let Some(max_age) = max_age {
            let age = i128::from(now) - i128::from(ts);
            if age > i128::from(max_age) || age < 0 {
                let age = i64::try_from(age).unwrap_or(i64::MIN);
                return Err(SessionError::Expired { age, max_age });
            }
        }
        if payload.starts_with('.') {
            return Err(SessionError::BadSignature("compressed payload"));
        }
        let bytes = b64::decode(payload).ok_or(SessionError::BadSignature("payload encoding"))?;
        serde_json::from_slice(&bytes).map_err(|_| SessionError::BadSignature("payload json"))
    }

    /// `verify_session_token(token, max_age)` at `now`. A "remember me" token
    /// is held to `REMEMBER_ME_MAX_AGE` whatever `max_age` is.
    pub fn verify(&self, token: &str, max_age: u64, now: u64) -> Result<(), SessionError> {
        let data = self.loads(token, None, now)?;
        let object = data.as_object().ok_or(SessionError::Payload)?;
        if object.get("admin") != Some(&serde_json::Value::Bool(true)) {
            return Err(SessionError::BadSignature("not an admin session"));
        }
        let max_age = if object.get("remember").is_some_and(truthy) {
            REMEMBER_ME_MAX_AGE
        } else {
            max_age
        };
        self.loads(token, Some(max_age), now).map(drop)
    }

    /// `verify` as a bool.
    pub fn verify_session_token(&self, token: &str, max_age: u64, now: u64) -> bool {
        self.verify(token, max_age, now).is_ok()
    }
}

fn truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}
```

Create `native/crates/omlx-auth/src/api_key.rs` (the `NOT_PRINTABLE` table was computed from Python 3.12 `str.isprintable` over all assigned non-ASCII code points):

```rust
// SPDX-License-Identifier: Apache-2.0
//! API key checks from `omlx/admin/auth.py`.

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

/// Non-ASCII code points for which Python 3.12 `str.isprintable` is false
/// (Unicode 15.0 categories Cc, Cf, Co, Zl, Zp, Zs; unassigned ones excluded).
const NOT_PRINTABLE: [(u32, u32); 27] = [
    (0x80, 0xa0),
    (0xad, 0xad),
    (0x600, 0x605),
    (0x61c, 0x61c),
    (0x6dd, 0x6dd),
    (0x70f, 0x70f),
    (0x890, 0x891),
    (0x8e2, 0x8e2),
    (0x1680, 0x1680),
    (0x180e, 0x180e),
    (0x2000, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x2064),
    (0x2066, 0x206f),
    (0x3000, 0x3000),
    (0xe000, 0xf8ff),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x1343f),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0001, 0xe0001),
    (0xe0020, 0xe007f),
    (0xf0000, 0xffffd),
    (0x100000, 0x10fffd),
];

fn py_isspace(c: char) -> bool {
    matches!(
        c as u32,
        0x09..=0x0d | 0x1c..=0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000
    )
}

fn py_isprintable(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x80 {
        return (0x20..0x7f).contains(&cp);
    }
    !NOT_PRINTABLE
        .iter()
        .any(|(lo, hi)| (*lo..=*hi).contains(&cp))
}

/// Constant-time comparison of the UTF-8 bytes of two keys.
pub fn compare_keys(provided: &str, expected: &str) -> bool {
    provided.len() == expected.len() && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

/// `verify_api_key`: false when either key is empty.
pub fn verify_api_key(provided: &str, server_key: &str) -> bool {
    !provided.is_empty() && !server_key.is_empty() && compare_keys(provided, server_key)
}

/// `verify_any_api_key`: the main key, then every non-empty sub key.
pub fn verify_any_api_key<'a>(
    provided: &str,
    main_key: Option<&str>,
    sub_keys: impl IntoIterator<Item = &'a str>,
) -> bool {
    if provided.is_empty() {
        return false;
    }
    if main_key.is_some_and(|k| !k.is_empty() && compare_keys(provided, k)) {
        return true;
    }
    sub_keys
        .into_iter()
        .any(|k| !k.is_empty() && compare_keys(provided, k))
}

/// First 8 hex digits of the SHA-256 of the key.
pub fn fingerprint_key(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `validate_api_key`: `Err` carries Python's message.
pub fn validate_api_key(key: &str) -> Result<(), &'static str> {
    if key.chars().count() < 4 {
        return Err("API key must be at least 4 characters");
    }
    if key.chars().any(py_isspace) {
        return Err("API key must not contain whitespace");
    }
    if !key.chars().all(py_isprintable) {
        return Err("API key must contain only printable characters");
    }
    if !key.is_ascii() {
        return Err("API key must contain only ASCII characters");
    }
    Ok(())
}
```

Create `native/crates/omlx-auth/examples/session_token.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! `session_token sign SECRET REMEMBER NOW` prints a token;
//! `session_token verify SECRET TOKEN MAX_AGE NOW` prints `true` or `false`.

use omlx_auth::SessionSigner;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |text: &str| text.parse::<u64>().ok();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["sign", secret, remember, now] => match (remember.parse::<bool>().ok(), number(now)) {
            (Some(remember), Some(now)) => {
                println!(
                    "{}",
                    SessionSigner::new(secret).create_session_token(remember, now)
                );
                std::process::ExitCode::SUCCESS
            }
            _ => std::process::ExitCode::from(2),
        },
        ["verify", secret, token, max_age, now] => match (number(max_age), number(now)) {
            (Some(max_age), Some(now)) => {
                println!(
                    "{}",
                    SessionSigner::new(secret).verify_session_token(token, max_age, now)
                );
                std::process::ExitCode::SUCCESS
            }
            _ => std::process::ExitCode::from(2),
        },
        _ => {
            eprintln!(
                "usage: session_token sign SECRET REMEMBER NOW | verify SECRET TOKEN MAX_AGE NOW"
            );
            std::process::ExitCode::from(2)
        }
    }
}
```

- [ ] **Step 4: Run the tests and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-auth`
Expected: `golden_session_tokens`: `test result: ok. 3 passed` (48 signed, 315 verified with 124 accepted and 16 Python errors, 110 API key cases); `session_edges`: `test result: ok. 3 passed`.
Run: `cd native && cargo fmt -p omlx-auth --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-auth --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-auth
git commit -m "feat(omlx-auth): itsdangerous-compatible admin session tokens and API key checks" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 8: web shell goldens extractor

**Model:** haiku
**Chain:** web
**Depends on:** none

**Files:**
- Create: `tests/conformance/extract/web_shells.py`
- Create: `tests/conformance/test_extract_web_shells.py`
- Create (generated): `tests/conformance/goldens/unit/web_shells/renders.jsonl`

**Interfaces:**
- Consumes: `apps/omlx-web/omlx_web/routes.py` (`set_host`, `WebUIHost`, `_sync_locale`, `templates.TemplateResponse`), the 12 locale files in `apps/omlx-web/omlx_web/i18n/` (cs, de, en, es, fr, it, ja, ko, pt-BR, ru, zh-TW, zh; 2515 string keys each).
- Produces: `web_shells.main(argv: list[str] | None = None) -> int`; CLI `python -m tests.conformance.extract.web_shells [--out DIR] [--dump DIR]` (`--dump` writes each page as `<lang>-<page>` for diffing). Golden `renders.jsonl`: 36 rows (12 languages x login/dashboard/chat) `{"language", "page", "version", "static_version", "main_api_key", "custom_theme", "context", "length", "sha256"}`; `length` and `sha256` are of the UTF-8 response body. The `static` global is overridden to `/admin/static/{path}?v=1700000000`; version is `1.2.3-golden`; language index i uses API key `sk-'<&>"é` when i is even (else `None`) and the custom theme `{"light": {"accent": "#ff0000", "surface": "</script><b>"}, "dark": {"accent": "#00ff00"}}` when i % 3 == 0 (else `None`). The pages total about 27 MB, so only digests are committed.

- [ ] **Step 1: Write the failing golden test**

Create `tests/conformance/test_extract_web_shells.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""The committed web_shells goldens are what the extractor produces today."""

from pathlib import Path

from tests.conformance.extract import web_shells

GOLDENS = Path(__file__).parent / "goldens" / "unit" / "web_shells"


def test_extractor_reproduces_committed_goldens(tmp_path: Path) -> None:
    assert web_shells.main(["--out", str(tmp_path)]) == 0
    produced = sorted(p.name for p in tmp_path.iterdir())
    assert produced == sorted(p.name for p in GOLDENS.iterdir())
    for name in produced:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name
```

- [ ] **Step 2: Run it and see it fail**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_web_shells.py`
Expected: `1 error`, with `E   ImportError: cannot import name 'web_shells' from 'tests.conformance.extract' (unknown location)`.

- [ ] **Step 3: Write the extractor**

Create `tests/conformance/extract/web_shells.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""Record jinja2 renders of the admin web shells for the minijinja port.

For every language in apps/omlx-web/omlx_web/i18n and each of login.html,
dashboard.html and chat.html, this renders the page through the unchanged
omlx_web.routes module (WebUIHost, _sync_locale, TemplateResponse) and records
the context together with the length and SHA-256 of the response body.

Run from the repository root:

    python -m tests.conformance.extract.web_shells [--out DIR] [--dump DIR]

--dump also writes every rendered page as <lang>-<page> for diffing.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
WEB_ROOT = REPO_ROOT / "apps" / "omlx-web"
DEFAULT_OUT = REPO_ROOT / "tests" / "conformance" / "goldens" / "unit" / "web_shells"
PAGES = ("login.html", "dashboard.html", "chat.html")
VERSION = "1.2.3-golden"
STATIC_VERSION = 1_700_000_000
API_KEY = "sk-'<&>\"é"
CUSTOM_THEME = {
    "light": {"accent": "#ff0000", "surface": "</script><b>"},
    "dark": {"accent": "#00ff00"},
}


def _languages() -> list[str]:
    return sorted(p.stem for p in (WEB_ROOT / "omlx_web" / "i18n").glob("*.json"))


def render_all() -> list[tuple[dict, str]]:
    sys.path.insert(0, str(WEB_ROOT))
    from starlette.requests import Request

    from omlx_web import routes
    from omlx_web.routes import WebUIHost

    state: dict = {}

    async def require_admin(request):
        return True

    routes.set_host(
        WebUIHost(
            version=VERSION,
            require_admin=require_admin,
            is_admin=lambda request: False,
            ui_language=lambda: state["language"],
            main_api_key=lambda: state["api_key"],
            custom_theme=lambda: state["custom_theme"],
        )
    )
    routes.templates.env.globals["static"] = (
        lambda path: f"/admin/static/{path}?v={STATIC_VERSION}"
    )
    request = Request(
        {
            "type": "http",
            "method": "GET",
            "path": "/admin",
            "headers": [],
            "query_string": b"",
            "server": ("127.0.0.1", 8000),
            "scheme": "http",
            "root_path": "",
        }
    )
    results = []
    for index, language in enumerate(_languages()):
        state["language"] = language
        state["api_key"] = API_KEY if index % 2 == 0 else None
        state["custom_theme"] = CUSTOM_THEME if index % 3 == 0 else None
        routes._sync_locale()
        for page in PAGES:
            if page == "login.html":
                context = {"api_key_configured": bool(state["api_key"])}
            elif page == "chat.html":
                context = {"api_key": state["api_key"] or ""}
            else:
                context = {}
            response = routes.templates.TemplateResponse(request, page, dict(context))
            body = bytes(response.body)
            case = {
                "language": language,
                "page": page,
                "version": VERSION,
                "static_version": STATIC_VERSION,
                "main_api_key": state["api_key"],
                "custom_theme": state["custom_theme"],
                "context": context,
                "length": len(body),
                "sha256": hashlib.sha256(body).hexdigest(),
            }
            results.append((case, body.decode("utf-8")))
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--dump", type=Path, default=None)
    args = parser.parse_args(argv)
    results = render_all()
    args.out.mkdir(parents=True, exist_ok=True)
    with open(args.out / "renders.jsonl", "w", encoding="utf-8") as handle:
        for case, _ in results:
            handle.write(json.dumps(case, sort_keys=True, ensure_ascii=False) + "\n")
    if args.dump is not None:
        args.dump.mkdir(parents=True, exist_ok=True)
        for case, html in results:
            (args.dump / f"{case['language']}-{case['page']}").write_text(html, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 4: Generate the golden and check its shape**

Run: `python -m tests.conformance.extract.web_shells && wc -l tests/conformance/goldens/unit/web_shells/renders.jsonl && sha256sum tests/conformance/goldens/unit/web_shells/renders.jsonl | cut -c1-16`
Expected: `36 tests/conformance/goldens/unit/web_shells/renders.jsonl` and `adbc012ed9bdd767` (under 1 s). The first row is `cs` / `login.html` with `"length": 225985` and `"sha256": "2cbe34c36c364f29beef3da7ef3fe7d29252c9200983c73416ce9865cfca7975"`.

- [ ] **Step 5: Run the golden test**

Run: `python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_web_shells.py`
Expected: `1 passed`.

- [ ] **Step 6: Commit**

```bash
git add tests/conformance/extract/web_shells.py tests/conformance/test_extract_web_shells.py tests/conformance/goldens/unit/web_shells
git commit -m "test(conformance): admin web shell render digests from jinja2" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 9: omlx-web shell renderer

**Model:** sonnet
**Chain:** web
**Depends on:** 8

**Files:**
- Modify: `native/crates/omlx-web/Cargo.toml` (add `sha2.workspace = true` under `[dev-dependencies]`)
- Modify: `native/crates/omlx-web/src/lib.rs`
- Create: `native/crates/omlx-web/src/pyfmt.rs`
- Test: `native/crates/omlx-web/tests/golden_web_shells.rs`, `native/crates/omlx-web/tests/locale_paths.rs`

**Interfaces:**
- Consumes: `renders.jsonl` (Task 8); templates, `i18n/` and `static/` under `apps/omlx-web/omlx_web/` (read at run time, never copied).
- Produces:
  - `pub enum Page { Login, Dashboard, Chat }` with `fn template(self) -> &'static str`.
  - `pub enum StaticVersion { FileMtime(PathBuf), Fixed(u64) }`.
  - `pub struct ShellContext { pub language: String, pub version: String, pub main_api_key: Option<String>, pub custom_theme: Option<serde_json::Value> }` (derives `Default`).
  - `pub enum WebError { Locale { path: PathBuf, message: String }, Template(minijinja::Error) }`.
  - `pub struct ShellRenderer` with `new(package_dir: impl Into<PathBuf>, static_version: StaticVersion) -> Result<Self, WebError>`, `locale(&self, language: &str) -> IndexMap<String, String>`, `render(&self, page: Page, ctx: &ShellContext) -> Result<String, WebError>`.
  - Render rules that make minijinja match jinja2 byte for byte: auto-escape `AutoEscape::Custom("markupsafe")` for `.html` names; a formatter that prints Python `str()` (`None`, `True`, `False`, undefined as empty) and escapes `& < > " '` as `&amp; &lt; &gt; &#34; &#39;`; `tojson` = `json.dumps(sort_keys=True)` with ensure_ascii and `<>&'` as `< > & '`; `forceescape`; str method `.replace(a, b)` via the unknown-method callback; globals `locale_json` (`json.dumps(locale, ensure_ascii=False)`), `current_lang`, `version`; functions `t`, `static`, `custom_theme`. Page context: login `{"api_key_configured": bool(key)}`, dashboard `{}`, chat `{"api_key": key or ""}`.

The minijinja 3.1.0 callback signatures are `set_formatter(fn(&mut Output, &mut State, &Value) -> Result<(), Error>)` and `set_unknown_method_callback(fn(&mut State, &Value, &str, &[Value]) -> Result<Value, Error>)`; `Value::from_pairs` builds maps (`Value::from_iter` builds sequences). A fresh `Environment` per render costs about 0.17 s for all 36 pages in release.

- [ ] **Step 1: Add the dev-dependency and write the failing tests**

In `native/crates/omlx-web/Cargo.toml`, the `[dev-dependencies]` table becomes:
```toml
[dev-dependencies]
similar.workspace = true
sha2.workspace = true
```

Create `native/crates/omlx-web/tests/golden_web_shells.rs` (on mismatch it writes the page under `CARGO_TARGET_TMPDIR` for diffing against `python -m tests.conformance.extract.web_shells --dump DIR`):

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_web::{Page, ShellContext, ShellRenderer, StaticVersion};
use sha2::{Digest, Sha256};

const GOLDENS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/web_shells"
);
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../apps/omlx-web/omlx_web"
);

#[test]
fn renders_like_jinja2() {
    let text = std::fs::read_to_string(format!("{GOLDENS}/renders.jsonl")).unwrap();
    let cases: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(cases.len(), 36);
    let mut mismatched = Vec::new();
    for case in &cases {
        let renderer = ShellRenderer::new(
            PACKAGE,
            StaticVersion::Fixed(case["static_version"].as_u64().unwrap()),
        )
        .unwrap();
        let page = match case["page"].as_str().unwrap() {
            "login.html" => Page::Login,
            "dashboard.html" => Page::Dashboard,
            _ => Page::Chat,
        };
        let ctx = ShellContext {
            language: case["language"].as_str().unwrap().to_string(),
            version: case["version"].as_str().unwrap().to_string(),
            main_api_key: case["main_api_key"].as_str().map(str::to_string),
            custom_theme: Some(case["custom_theme"].clone()).filter(|v| !v.is_null()),
        };
        let html = renderer.render(page, &ctx).unwrap();
        let digest: String = Sha256::digest(html.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if digest != case["sha256"].as_str().unwrap()
            || html.len() as u64 != case["length"].as_u64().unwrap()
        {
            let out = format!(
                "{}/web-shell-mismatch-{}-{}",
                env!("CARGO_TARGET_TMPDIR"),
                ctx.language,
                page.template()
            );
            std::fs::write(&out, &html).unwrap();
            mismatched.push(out);
        }
    }
    assert_eq!(mismatched, Vec::<String>::new());
}
```

Create `native/crates/omlx-web/tests/locale_paths.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
use omlx_web::{ShellRenderer, StaticVersion};

const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../apps/omlx-web/omlx_web"
);

#[test]
fn languages_outside_i18n_fall_back_to_english() {
    let renderer = ShellRenderer::new(PACKAGE, StaticVersion::Fixed(1)).unwrap();
    let english = renderer.locale("en");
    assert_eq!(english.len(), 2515);
    assert_ne!(renderer.locale("de"), english);
    assert_eq!(renderer.locale("de").len(), 2515);
    for language in ["xx", "../i18n/de", "de/../de", "/etc/passwd", ""] {
        assert_eq!(renderer.locale(language), english, "{language:?}");
    }
}

#[test]
fn missing_package_is_a_locale_error() {
    let err = ShellRenderer::new("/nonexistent-omlx-web", StaticVersion::Fixed(1)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "/nonexistent-omlx-web/i18n/en.json: No such file or directory (os error 2)"
    );
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-web`
Expected: compile failure `error[E0432]: unresolved imports `omlx_web::Page`, ...`.

- [ ] **Step 3: Implement**

Replace `native/crates/omlx-web/src/lib.rs` with:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The admin web shells (`login.html`, `dashboard.html`, `chat.html`) rendered
//! with minijinja exactly as `apps/omlx-web/omlx_web/routes.py` renders them
//! with jinja2.

mod pyfmt;

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use minijinja::Value;
use minijinja::{AutoEscape, Environment, Error, ErrorKind};

/// Errors from loading locales or rendering a shell.
#[derive(Debug, thiserror::Error)]
pub enum WebError {
    /// `en.json` could not be read or is not a JSON object of strings.
    #[error("{path}: {message}")]
    Locale { path: PathBuf, message: String },
    /// minijinja failed to load or render a template.
    #[error(transparent)]
    Template(#[from] Error),
}

/// One of the three shell pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Login,
    Dashboard,
    Chat,
}

impl Page {
    /// Template file name.
    pub fn template(self) -> &'static str {
        match self {
            Page::Login => "login.html",
            Page::Dashboard => "dashboard.html",
            Page::Chat => "chat.html",
        }
    }
}

/// How `static(path)` computes the cache-busting query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticVersion {
    /// `?v=<mtime>` of the file under this directory; no query when it is not a file.
    FileMtime(PathBuf),
    /// `?v=<n>` for every path.
    Fixed(u64),
}

/// Per-request values the Python host supplies.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShellContext {
    /// UI language code, e.g. `en` or `pt-BR`.
    pub language: String,
    /// Server version string.
    pub version: String,
    /// `auth.api_key`, if one is set.
    pub main_api_key: Option<String>,
    /// What `custom_theme()` returns.
    pub custom_theme: Option<serde_json::Value>,
}

type Locale = indexmap::IndexMap<String, String>;

/// Renders the shells from an `omlx_web` package directory.
#[derive(Debug, Clone)]
pub struct ShellRenderer {
    package_dir: PathBuf,
    static_version: StaticVersion,
    english: Locale,
}

fn read_locale(path: &Path) -> Result<Locale, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn safe_relative(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| path.to_path_buf())
}

impl ShellRenderer {
    /// `package_dir` holds `templates/`, `i18n/` and `static/`.
    pub fn new(
        package_dir: impl Into<PathBuf>,
        static_version: StaticVersion,
    ) -> Result<Self, WebError> {
        let package_dir = package_dir.into();
        let path = package_dir.join("i18n").join("en.json");
        let english = read_locale(&path).map_err(|message| WebError::Locale { path, message })?;
        Ok(Self {
            package_dir,
            static_version,
            english,
        })
    }

    /// `_load_locale`: English overlaid with `<language>.json`; English alone
    /// when that file is missing, unreadable or names a path outside `i18n/`.
    pub fn locale(&self, language: &str) -> Locale {
        let mut locale = self.english.clone();
        if language != "en"
            && let Some(file) = safe_relative(&format!("{language}.json"))
            && file.components().count() == 1
            && let Ok(overlay) = read_locale(&self.package_dir.join("i18n").join(file))
        {
            locale.extend(overlay);
        }
        locale
    }

    fn static_url(&self, path: &str) -> String {
        match &self.static_version {
            StaticVersion::Fixed(v) => format!("/admin/static/{path}?v={v}"),
            StaticVersion::FileMtime(dir) => {
                let mtime = safe_relative(path)
                    .and_then(|p| std::fs::metadata(dir.join(p)).ok())
                    .filter(std::fs::Metadata::is_file)
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                match mtime {
                    Some(d) => format!("/admin/static/{path}?v={}", d.as_secs()),
                    None => format!("/admin/static/{path}"),
                }
            }
        }
    }

    /// Renders `page` as the `/admin` routes do.
    pub fn render(&self, page: Page, ctx: &ShellContext) -> Result<String, WebError> {
        let locale = self.locale(&ctx.language);
        let mut env = Environment::new();
        let templates = self.package_dir.join("templates");
        env.set_loader(move |name| match safe_relative(name) {
            Some(rel) => match std::fs::read_to_string(templates.join(rel)) {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(
                    Error::new(ErrorKind::InvalidOperation, "cannot read template").with_source(e),
                ),
            },
            None => Ok(None),
        });
        env.set_auto_escape_callback(|name| {
            if name.ends_with(".html") {
                AutoEscape::Custom("markupsafe".into())
            } else {
                AutoEscape::None
            }
        });
        env.set_formatter(pyfmt::formatter);
        env.add_filter("tojson", pyfmt::tojson);
        env.add_filter("forceescape", pyfmt::forceescape);
        env.set_unknown_method_callback(pyfmt::str_methods);
        env.add_global("locale_json", Value::from(pyfmt::dumps_non_ascii(&locale)));
        env.add_global("current_lang", Value::from(ctx.language.as_str()));
        env.add_global("version", Value::from(ctx.version.as_str()));
        let theme = ctx
            .custom_theme
            .as_ref()
            .map(pyfmt::from_json)
            .unwrap_or(Value::from(()));
        env.add_function("custom_theme", move || theme.clone());
        env.add_function("t", move |key: String| match locale.get(&key) {
            Some(text) => text.clone(),
            None => key,
        });
        let urls = self.clone();
        env.add_function("static", move |path: String| urls.static_url(&path));
        let key = ctx.main_api_key.as_deref();
        let page_ctx = match page {
            Page::Login => Value::from_pairs([(
                "api_key_configured",
                Value::from(key.is_some_and(|k| !k.is_empty())),
            )]),
            Page::Dashboard => Value::from_pairs(Vec::<(&str, Value)>::new()),
            Page::Chat => Value::from_pairs([("api_key", Value::from(key.unwrap_or("")))]),
        };
        Ok(env.get_template(page.template())?.render(page_ctx)?)
    }
}
```

Create `native/crates/omlx-web/src/pyfmt.rs`:

```rust
// SPDX-License-Identifier: Apache-2.0
//! The jinja2 and markupsafe behaviour the shells depend on.

use std::fmt::Write as _;

use minijinja::value::{Value, ValueKind};
use minijinja::{AutoEscape, Error, ErrorKind, Output, State};

fn escape_into(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// Python `str()` of a template value.
fn py_str(value: &Value) -> String {
    match value.kind() {
        ValueKind::Undefined => String::new(),
        ValueKind::None => "None".into(),
        ValueKind::Bool if value.is_true() => "True".into(),
        ValueKind::Bool => "False".into(),
        _ => value.to_string(),
    }
}

/// Writes `{{ value }}`: Python `str()`, markupsafe-escaped unless safe.
pub fn formatter(out: &mut Output, state: &mut State, value: &Value) -> Result<(), Error> {
    let text = py_str(value);
    if value.is_safe() || matches!(state.auto_escape(), AutoEscape::None) {
        return out.write_str(&text).map_err(Error::from);
    }
    let mut escaped = String::with_capacity(text.len());
    escape_into(&text, &mut escaped);
    out.write_str(&escaped).map_err(Error::from)
}

fn json_string(text: &str, ascii: bool, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (ascii && (c as u32) > 0x7e) => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn sorted_json(value: &Value, out: &mut String) -> Result<(), Error> {
    match value.kind() {
        ValueKind::Undefined | ValueKind::None => out.push_str("null"),
        ValueKind::Bool => out.push_str(if value.is_true() { "true" } else { "false" }),
        ValueKind::Number => out.push_str(&value.to_string()),
        ValueKind::String => json_string(value.as_str().unwrap_or_default(), true, out),
        ValueKind::Seq => {
            out.push('[');
            for (i, item) in value.try_iter()?.enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                sorted_json(&item, out)?;
            }
            out.push(']');
        }
        ValueKind::Map => {
            let mut keys: Vec<Value> = value.try_iter()?.collect();
            keys.sort_by(|a, b| {
                a.as_str()
                    .unwrap_or_default()
                    .cmp(b.as_str().unwrap_or_default())
            });
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                json_string(key.as_str().unwrap_or_default(), true, out);
                out.push_str(": ");
                sorted_json(&value.get_item(key)?, out)?;
            }
            out.push('}');
        }
        _ => {
            return Err(Error::new(
                ErrorKind::InvalidOperation,
                "value is not JSON serializable",
            ));
        }
    }
    Ok(())
}

/// jinja2 `tojson`: `json.dumps(sort_keys=True)` with `<`, `>`, `&`, `'`
/// written as `<`, `>`, `&`, `'`.
pub fn tojson(value: Value) -> Result<Value, Error> {
    let mut text = String::new();
    sorted_json(&value, &mut text)?;
    let text = text
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\'', "\\u0027");
    Ok(Value::from_safe_string(text))
}

/// jinja2 `forceescape`.
pub fn forceescape(value: Value) -> Value {
    let mut escaped = String::new();
    escape_into(&py_str(&value), &mut escaped);
    Value::from_safe_string(escaped)
}

/// Python `str` methods the templates call that minijinja lacks.
pub fn str_methods(
    _state: &mut State,
    value: &Value,
    method: &str,
    args: &[Value],
) -> Result<Value, Error> {
    match (method, value.as_str(), args) {
        ("replace", Some(text), [old, new]) => {
            Ok(Value::from(text.replace(&py_str(old), &py_str(new))))
        }
        _ => Err(Error::from(ErrorKind::UnknownMethod)),
    }
}

/// `json.dumps(locale, ensure_ascii=False)`.
pub fn dumps_non_ascii(locale: &indexmap::IndexMap<String, String>) -> String {
    let mut out = String::from("{");
    for (i, (key, text)) in locale.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        json_string(key, false, &mut out);
        out.push_str(": ");
        json_string(text, false, &mut out);
    }
    out.push('}');
    out
}

/// A JSON value as a template value, keeping key order.
pub fn from_json(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::from(()),
        serde_json::Value::Bool(b) => Value::from(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => Value::from(n.as_f64().unwrap_or(f64::NAN)),
        },
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => {
            Value::from(items.iter().map(from_json).collect::<Vec<_>>())
        }
        serde_json::Value::Object(map) => {
            Value::from_pairs(map.iter().map(|(k, v)| (k.as_str(), from_json(v))))
        }
    }
}
```

- [ ] **Step 4: Run the tests and lints**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-web`
Expected: `golden_web_shells`: `test renders_like_jinja2 ... ok` (36 of 36 digests and lengths equal, about 1.4 s in debug); `locale_paths`: `test result: ok. 2 passed`.
Run: `cd native && cargo fmt -p omlx-web --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-web --all-targets -- -D warnings`
Expected: clean. `git status --short native/Cargo.lock` shows ` M` (cargo added `"sha2"` to the `omlx-web` entry); do not stage it.

- [ ] **Step 5: Commit**

```bash
git add native/crates/omlx-web
git commit -m "feat(omlx-web): render admin shells with minijinja, byte-identical to jinja2" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01YM6xRXK2P89VR6jYATKPNa"
```

### Task 10: exit check (E4, E5, E6)

**Model:** sonnet
**Chain:** exit
**Depends on:** 1, 2, 3, 4, 5, 6, 7, 8, 9

**Files:**
- Create (git-excluded workspace, not committed): `.superpowers/sdd/control-plane/e6_cross_check.py`, `.superpowers/sdd/control-plane/exit-results.md`

**Interfaces:**
- Consumes: every crate, extractor and golden from Tasks 1-9; the `session_token` example (Task 7).
- Produces: `exit-results.md` with one line per criterion and the commands' summary lines. No source file changes. If any check fails, stop and report the failing output instead of editing code in this task.

- [ ] **Step 1: Python side still matches the committed goldens**

Run: `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && python -m pytest -p no:cacheprovider -n 0 tests/conformance/test_extract_settings.py tests/conformance/test_extract_session_tokens.py tests/conformance/test_extract_web_shells.py tests/test_settings.py`
Expected: `355 passed` (352 + 3), one pre-existing `PydanticDeprecatedSince20` warning.

- [ ] **Step 2: Lints for the three crates**

Run: `cd native && cargo fmt -p omlx-config -p omlx-auth -p omlx-web --check && CARGO_BUILD_JOBS=2 cargo clippy -p omlx-config -p omlx-auth -p omlx-web --all-targets -- -D warnings`
Expected: no fmt output; clippy `Finished` with no warnings.
Run: `grep -rnE 'unwrap\(\)|expect\(|unsafe|TODO|FIXME|println!|dbg!' native/crates/omlx-config/src native/crates/omlx-auth/src native/crates/omlx-web/src`
Expected: no output.

- [ ] **Step 3: E4, 36 of 36 shells byte-identical to jinja2**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-web`
Expected: `test renders_like_jinja2 ... ok` and `test result: ok. 2 passed` for `locale_paths`.

- [ ] **Step 4: E5, settings.json byte-identical for the inputs of tests/test_settings.py**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-config`
Expected: all binaries `ok`: `golden_sections` (135 sections), `golden_files` (128 documents and their `validate()` messages, 54 non-empty), `golden_store` (125 saved files, 6 patches), `store` (4), `edge_floats` (2), `pyjson_round_trip` (1).

- [ ] **Step 5: E6, tokens verify across implementations in both directions**

Run: `cd native && CARGO_BUILD_JOBS=2 cargo test -p omlx-auth && CARGO_BUILD_JOBS=2 cargo build -p omlx-auth --example session_token`
Expected: `golden_session_tokens` 3 passed, `session_edges` 3 passed; the build ends `Finished`.

Create `.superpowers/sdd/control-plane/e6_cross_check.py`:

```python
# SPDX-License-Identifier: Apache-2.0
"""E6: tokens cross-verify between omlx.admin.auth and the omlx-auth session_token example."""

import subprocess
import sys
from unittest import mock

from omlx.admin import auth

BIN = sys.argv[1]
SECRET = "e6-cross-secret"
NOW = 1_700_000_000
auth.init_auth(SECRET)

def at(t):
    return mock.patch("itsdangerous.timed.time.time", return_value=t + 0.5)

def rust(*args):
    return subprocess.run([BIN, *map(str, args)], check=True, capture_output=True, text=True).stdout.strip()

def tamper(token):
    p, ts, sig = token.split(".")
    return p + "." + ts + "." + ("A" if sig[0] != "A" else "B") + sig[1:]

rows = []
for remember, limit in ((False, 86400), (True, 2592000)):
    with at(NOW):
        py_token = auth.create_session_token(remember=remember)
    rs_token = rust("sign", SECRET, str(remember).lower(), NOW)
    rows.append(("same_token", remember, py_token == rs_token, True))
    for label, now, token in (("fresh", NOW + limit, None), ("expired", NOW + limit + 1, None), ("tampered", NOW, "t")):
        want = label == "fresh"
        for direction, tok in (("py->rs", py_token), ("rs->py", rs_token)):
            tok = tamper(tok) if token else tok
            if direction == "py->rs":
                got = rust("verify", SECRET, tok, 86400, now) == "true"
            else:
                with at(now):
                    got = auth.verify_session_token(tok, max_age=86400)
            rows.append((label + " " + direction, remember, got, want))
bad = [r for r in rows if r[2] != r[3]]
for r in rows:
    print(*r)
print(f"E6 {len(rows) - len(bad)}/{len(rows)}")
sys.exit(1 if bad else 0)
```

Run (from the worktree root): `. /tmp/claude-0/s/147748966392/scratchpad/pyref/bin/activate && PYTHONPATH=$PWD python .superpowers/sdd/control-plane/e6_cross_check.py native/target/debug/examples/session_token`
Expected: 14 rows, the last line `E6 14/14`, exit status 0. The rows cover both max ages (86400 without remember, 2592000 with remember): identical tokens from both signers, fresh tokens accepted in both directions at exactly the limit, tokens one second past the limit rejected by both, and tampered signatures rejected by both:
```
same_token False True True
fresh py->rs False True True
fresh rs->py False True True
expired py->rs False False False
expired rs->py False False False
tampered py->rs False False False
tampered rs->py False False False
same_token True True True
fresh py->rs True True True
fresh rs->py True True True
expired py->rs True False False
expired rs->py True False False
tampered py->rs True False False
tampered rs->py True False False
E6 14/14
```

- [ ] **Step 6: Record the results**

Write `.superpowers/sdd/control-plane/exit-results.md` with: the branch head (`git rev-parse --short HEAD`), one line each for E4 (`36/36`), E5 (`135 sections, 128 files, 54 validate cases, 125 saved, 6 patches`) and E6 (`14/14`), the pytest summary line from Step 1, and the output of `git status --short` (expected: only ` M native/Cargo.lock`, which is left unstaged for the merge because the base lock is stale). Nothing is committed in this task.

---

## Self-Review

**Spec coverage.** E4 (36/36 renders byte-identical to jinja2): Tasks 8, 9, checked in Task 10 Step 3. E5 (Rust `settings.json` byte-identical to Python for the inputs of `tests/test_settings.py`): Task 1 captures those inputs by running the suite itself as a plugin; Tasks 2-5 replay section round trips, whole-file serialization, `validate()` messages, `save()` output after `ensure_directories`, and the two raw-file patch operations; Task 10 Step 4. E6 (itsdangerous tokens verify in Rust and back, both max ages, expired and tampered rejected by both): Task 6 goldens cover 4 keys, 6 timestamps, 8 clock offsets, 2 max ages, 13 mutations, 10 payload shapes and a wrong key; Task 10 Step 5 adds the live two-way check through the `session_token` example. R9: no routes are ported; `omlx-web` is a library rendering the three shells.

**Step scan.** Every implementation task has a failing test, a run that fails with the stated compiler or import error, the full implementation, a passing run with exact counts, fmt and clippy, and a commit limited to owned paths. Every code block was compiled, linted and run in a scratch copy of the repository at `5e83f23` in the same staged order (`lib.rs` contents per task are the staged versions), so each task builds on its own. Task 10 changes no source.

**Type consistency.** `pyjson::Value`/`Map` and `ConfigError` from Task 2 are the only value and error types in `omlx-config`; `Settings`, `Loaded` (Task 4) and `store::*` (Task 5) take `&Path` bases and return `Result<_, ConfigError>`. `SessionSigner::{create_session_token, verify_session_token}` in Task 7 are what the example and Task 10 call; `now` is always `u64` seconds. `ShellRenderer::new(PACKAGE, StaticVersion::Fixed(_))`, `render(Page, &ShellContext)` and `locale(&str)` in Task 9 match both test files.

**Review Focus.** Items 1-2 are `tests/store.rs` (Task 5), item 3 is `tests/session_edges.rs` (Task 7), item 4 is `tests/locale_paths.rs` (Task 9), item 5 is `tests/edge_floats.rs` (Task 2). None of them is reachable through the goldens alone.

**Proportion.** Chains `config` (Tasks 1-5), `auth` (6-7) and `web` (8-9) touch disjoint files and may run in parallel in one worktree; the only shared file cargo rewrites is `native/Cargo.lock`, which no task stages. Task 3 is about 1,000 lines, above the 800-line guide: it is one module of 18 section types sharing private conversion helpers, and the code is given in full, so splitting it would add coordination without reducing risk. Tasks 1, 6 and 8 are small because the extractors are given in full and generated goldens are not counted.
