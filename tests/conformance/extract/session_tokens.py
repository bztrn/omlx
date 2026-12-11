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
DEFAULT_OUT = (
    REPO_ROOT / "tests" / "conformance" / "goldens" / "unit" / "session_tokens"
)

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
    "",
    "abc",
    "abcd",
    "sk-golden-123",
    "ab cd",
    "ab\tcd",
    "abcd\n",
    "abc\x00",
    "abc\x7f",
    "abcd\x1c",
    "abcd\x85",
    "abcd\xa0",
    "abcd\xad",
    "abcd​",
    "abcd ",
    "abcd　",
    "café",
    "éééé",
    "key\U0001f600",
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
                cases.append(
                    {"key": key, "ts": ts, "remember": remember, "token": token}
                )
    return cases


def _mutations(token: str) -> list[tuple[str, str]]:
    payload, ts, sig = token.split(".")
    flip = {"A": "B", "B": "A"}
    out = [
        (
            "flip_payload",
            payload[:-1] + ("A" if payload[-1] != "A" else "B") + "." + ts + "." + sig,
        ),
        (
            "flip_timestamp",
            payload + "." + ts[:-1] + ("A" if ts[-1] != "A" else "B") + "." + sig,
        ),
        (
            "flip_signature",
            payload + "." + ts + "." + sig[:-1] + flip.get(sig[-1], "A"),
        ),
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
        case = {
            "kind": kind,
            "key": key,
            "token": token,
            "now": now,
            "max_age": max_age,
        }
        with _at(now + 0.5):
            try:
                case["valid"] = auth.verify_session_token(token, max_age=max_age)
            except Exception as exc:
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
                    record(
                        "session" if not remember else "remember",
                        key,
                        token,
                        VERIFY_TS + offset,
                        max_age,
                    )
            for name, mutated in _mutations(token):
                record(name, key, mutated, VERIFY_TS, 86400)
        for payload in PAYLOAD_VARIANTS:
            with _at(VERIFY_TS + 0.5):
                token = auth._serializer.dumps(payload)
            for offset in (0, 86401):
                record(
                    "payload:" + json.dumps(payload),
                    key,
                    token,
                    VERIFY_TS + offset,
                    86400,
                )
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
        cases.append(
            {"op": "fingerprint", "key": key, "fingerprint": auth.fingerprint_key(key)}
        )
    for provided in API_KEYS:
        for expected in ("sk-golden-123", "café", ""):
            cases.append(
                {
                    "op": "verify",
                    "provided": provided,
                    "expected": expected,
                    "compare": auth.compare_keys(provided, expected),
                    "verify": auth.verify_api_key(provided, expected),
                }
            )
    subs = [mock.Mock(key="sub-one"), mock.Mock(key=""), mock.Mock(key="café")]
    for provided in ("sk-golden-123", "sub-one", "café", "", "nope"):
        for main in ("sk-golden-123", "", None):
            cases.append(
                {
                    "op": "verify_any",
                    "provided": provided,
                    "main": main,
                    "sub_keys": [s.key for s in subs],
                    "result": auth.verify_any_api_key(provided, main, subs),
                }
            )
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
    secret = os.environ.get("OMLX_SECRET_KEY")
    try:
        write_jsonl(args.out / "sign.jsonl", sign_cases())
        write_jsonl(args.out / "verify.jsonl", verify_cases())
        write_jsonl(args.out / "api_keys.jsonl", api_key_cases())
    finally:
        if secret is not None:
            os.environ["OMLX_SECRET_KEY"] = secret
    return 0


if __name__ == "__main__":
    sys.exit(main())
