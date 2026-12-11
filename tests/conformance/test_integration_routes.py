# SPDX-License-Identifier: Apache-2.0
"""Every operation of the OpenAPI snapshot has an owner in the front door's route table."""

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SNAPSHOT = ROOT / "tests/conformance/goldens/http/openapi.json"
TABLE = ROOT / "native/crates/omlx-server/src/route_table.rs"

HTTP_METHODS = ("get", "put", "post", "delete", "options", "head", "patch", "trace")
RULE = re.compile(r'^\s*r\(Method::([A-Z]+), "([^"]+)", G::\w+\),$', re.M)
DEFAULT_OWNER = re.compile(r"default: Owner::(\w+),")
CONVERTER = re.compile(r"\{(\w+):\w+\}")


def operations() -> set[tuple[str, str]]:
    """(METHOD, path template) for every operation of the snapshot."""
    spec = json.loads(SNAPSHOT.read_text(encoding="utf-8"))
    return {
        (method.upper(), path)
        for path, item in spec["paths"].items()
        for method in item
        if method in HTTP_METHODS
    }


def rules() -> set[tuple[str, str]]:
    """(METHOD, path template) for every rule; FastAPI converters dropped as OpenAPI does."""
    return {
        (method, CONVERTER.sub(r"{\1}", pattern))
        for method, pattern in RULE.findall(TABLE.read_text(encoding="utf-8"))
    }


def unowned(wanted: set[tuple[str, str]], owned: set[tuple[str, str]]) -> list[str]:
    return sorted(f"{method} {path}" for method, path in wanted - owned)


def test_every_openapi_operation_has_a_rule():
    found = operations()
    assert len(found) == 151
    assert unowned(found, rules()) == []


def test_rules_carry_an_owner():
    text = TABLE.read_text(encoding="utf-8")
    assert DEFAULT_OWNER.findall(text) == ["Python"]
    assert len(RULE.findall(text)) == text.count("    r(Method::")


def test_a_missing_rule_is_reported():
    owned = rules() - {("POST", "/v1/chat/completions")}
    assert unowned(operations(), owned) == ["POST /v1/chat/completions"]
