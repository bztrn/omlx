# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for the tool-call parsers.

Runs the existing tool-calling tests with the reference functions wrapped,
keeps the inputs of every top-level call, then recomputes each output on
clean reference code with external parsers replayed from transcripts.
Also holds the recording framework the thinking and stream_filter
extractors import.
"""

import argparse
import builtins
import contextlib
import inspect
import json
import logging
import math
import random
import sys
import threading
import types
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[3]

GOLDEN_ROOT = ROOT / "tests" / "conformance" / "goldens" / "unit"
MAX_RECORD_BYTES = 16384
MAX_CHUNKED_CHARS = 2048
MIN_CHUNKINGS = 2000
PYTEST_ARGS = ["-p", "no:cacheprovider", "-n", "0", "-q", "-k", "not harmony"]
CAUGHT = (
    "ValueError",
    "KeyError",
    "TypeError",
    "AttributeError",
    "SyntaxError",
    "RecursionError",
)


class UnsupportedError(Exception):
    """An input that the wire format or the replay cannot represent."""


def _check_str(s):
    if any(0xD800 <= ord(ch) <= 0xDFFF for ch in s):
        raise UnsupportedError("lone surrogate")
    return s


def enc(v):
    """Encode a Python value as JSON that keeps int, float, tuple and dict exact."""
    if v is None or v is True or v is False:
        return v
    if isinstance(v, int):
        return v if -(2**63) <= v < 2**63 else {"$int": str(v)}
    if isinstance(v, float):
        if math.isnan(v):
            return {"$float": "nan"}
        if math.isinf(v):
            return {"$float": "inf" if v > 0 else "-inf"}
        return {"$float": repr(v)}
    if isinstance(v, str):
        return _check_str(v)
    if isinstance(v, list):
        return [enc(x) for x in v]
    if isinstance(v, tuple):
        return {"$tuple": [enc(x) for x in v]}
    if isinstance(v, dict):
        if all(isinstance(k, str) and not k.startswith("$") for k in v):
            return {_check_str(k): enc(x) for k, x in v.items()}
        return {"$dict": [[enc(k), enc(x)] for k, x in v.items()]}
    return {"$opaque": type(v).__name__}


def dec(w):
    """Inverse of ``enc``; opaque values cannot be rebuilt."""
    if isinstance(w, list):
        return [dec(x) for x in w]
    if isinstance(w, dict):
        if len(w) == 1:
            ((k, x),) = w.items()
            if k == "$int":
                return int(x)
            if k == "$float":
                return float(x)
            if k == "$tuple":
                return tuple(dec(i) for i in x)
            if k == "$dict":
                return {dec(a): dec(b) for a, b in x}
            if k == "$opaque":
                raise UnsupportedError("opaque value")
        return {k: dec(x) for k, x in w.items()}
    return w


def error_name(exc):
    """Name of the first exception class the parse chain distinguishes."""
    for cls in type(exc).__mro__:
        if cls.__name__ in CAUGHT:
            return cls.__name__
    return "Exception"


_RAISE = {name: getattr(builtins, name) for name in CAUGHT}
_RAISE["Exception"] = Exception

_state = threading.local()


def depth():
    return getattr(_state, "depth", 0)


def describe_tools(tools):
    """``tools`` as an external parser received it: ``None``, or its type name and
    the 64-bit FNV-1a digest of its canonical wire JSON."""
    if tools is None:
        return None
    canonical = json.dumps(
        enc(tools), sort_keys=True, ensure_ascii=False, separators=(",", ":")
    )
    digest = 0xCBF29CE484222325
    for byte in canonical.encode("utf-8"):
        digest = ((digest ^ byte) * 0x100000001B3) % 2**64
    return f"{type(tools).__name__}:{digest:016x}"


class Replay:
    """External parser that answers from a transcript, in call order."""

    def __init__(self, entries, module=None):
        self.entries = list(entries)
        self.index = 0
        self.__module__ = module

    def __call__(self, text, tools=None):
        if self.index >= len(self.entries):
            raise UnsupportedError("transcript exhausted")
        entry = self.entries[self.index]
        self.index += 1
        if entry["text"] != text or entry["tools"] != describe_tools(tools):
            raise UnsupportedError("transcript mismatch")
        if "raises" in entry:
            raise _RAISE[entry["raises"]]("replayed")
        return dec(entry["result"])


class Logged:
    """Wraps an external parser and appends each answer to ``log``."""

    def __init__(self, inner, log):
        self.inner = inner
        self.log = log
        self.__module__ = getattr(inner, "__module__", None)

    def __call__(self, text, tools=None):
        entry = {"text": text, "tools": describe_tools(tools)}
        try:
            result = self.inner(text, tools)
        except Exception as exc:
            self.log.append({**entry, "raises": error_name(exc)})
            raise
        self.log.append({**entry, "result": enc(result)})
        return result


TOK_ATTRS = (
    "has_tool_calling",
    "tool_call_start",
    "tool_call_end",
    "chat_template",
    "think_start",
    "name_or_path",
)
_MISSING = object()


def capture_tokenizer(tok):
    """Tokenizer attributes the tool-call code reads, or None for no tokenizer."""
    if tok is None:
        return None
    profile = {}
    for attr in TOK_ATTRS:
        value = getattr(tok, attr, _MISSING)
        if value is _MISSING:
            continue
        if value is not None and not isinstance(value, (str, bool)):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        profile[attr] = value
    parser = getattr(tok, "tool_parser", _MISSING)
    if parser is not _MISSING:
        if parser is None:
            profile["tool_parser"] = None
        elif callable(parser):
            module = getattr(parser, "__module__", None)
            profile["tool_parser"] = {
                "module": module if isinstance(module, str) else None
            }
        else:
            raise UnsupportedError("tokenizer.tool_parser is not callable")
    return profile


def rebuild_tokenizer(profile, native):
    if profile is None:
        return None
    attrs = dict(profile)
    parser = attrs.pop("tool_parser", _MISSING)
    tok = types.SimpleNamespace(**attrs)
    if parser is not _MISSING:
        tok.tool_parser = None if parser is None else Replay(native, parser["module"])
    return tok


class K2Hook:
    """Routes the K2 Horizon group parser through a log or a replay."""

    def __init__(self):
        import omlx.patches.k2_horizon.tool_parser as k2

        self.module = k2
        self.real = k2.parse_tool_groups

    def log_into(self, log):
        real = self.real

        def logged(text, tools=None):
            entry = {"text": text, "tools": describe_tools(tools)}
            try:
                cleaned, calls = real(text, tools)
            except Exception as exc:
                log.append({**entry, "raises": error_name(exc)})
                raise
            log.append({**entry, "result": enc([cleaned, calls])})
            return cleaned, calls

        self.module.parse_tool_groups = logged

    def replay(self, entries):
        replay = Replay(entries)

        def replayed(text, tools=None):
            cleaned, calls = replay(text, tools)
            return cleaned, calls

        self.module.parse_tool_groups = replayed

    def restore(self):
        self.module.parse_tool_groups = self.real


def run_corpus(test_files, install, uninstall):
    """Run the corpus tests in-process with recording hooks installed."""
    install()
    try:
        pytest.main([*PYTEST_ARGS, *[str(ROOT / f) for f in test_files]])
    finally:
        uninstall()


def write_jsonl(path, records):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        for rec in records:
            fh.write(json.dumps(rec, ensure_ascii=False) + "\n")


def keep_small(records, dropped):
    """Deduplicate by canonical JSON and drop records over the size cap."""
    seen = set()
    out = []
    for rec in records:
        line = json.dumps(rec, ensure_ascii=False)
        if line in seen:
            continue
        seen.add(line)
        if len(line.encode("utf-8")) > MAX_RECORD_BYTES:
            dropped["oversized"] = dropped.get("oversized", 0) + 1
            continue
        out.append(rec)
    return out


def chunkings(text, count, seed):
    """``count`` random splits of ``text`` into non-empty chunks."""
    rng = random.Random(seed)
    result = []
    for _ in range(count):
        chunks = []
        pos = 0
        while pos < len(text):
            size = rng.choice((1, 1, 2, 3, 4, 5, 8, 13, 32))
            chunks.append(text[pos : pos + size])
            pos += size
        result.append(chunks)
    return result


# ---------------------------------------------------------------------------
# tool_calls unit
# ---------------------------------------------------------------------------

CORPUS = [
    "tests/test_tool_calling.py",
    "tests/test_output_parser.py",
    "tests/test_deepseek_v41_tool_output.py",
    "tests/test_k2_tool_protocol.py",
    "tests/test_parser_tool_calls.py",
]
FUNCS = [
    "parse_tool_calls",
    "parse_qwen_tool_calls",
    "extract_tool_calls_with_thinking",
    "parse_tool_calls_with_thinking_fallback",
    "sanitize_tool_call_markup",
    "repair_parameter_open_tags",
    "_coerce_param_value",
    "_json_value_end",
    "_marker_payloads",
    "_strip_marker_spans",
    "_parse_xml_tool_calls",
    "_parse_namespaced_tool_calls",
    "_parse_attribute_function_tool_calls",
    "_parse_hermes_tool_calls",
    "_parse_bracket_tool_calls",
    "_parse_gemma4_tool_call_fallback",
    "_gemma4_args_to_json_robust",
    "_repair_json_value",
    "_serialize_tool_call_arguments",
    "_wrap_naked_function_calls",
    "_remap_tool_call_names",
]


def _qwen_recovery(schema, value):
    """A recovered qwen call (outer close missing) for tool ``f`` with ``schema``."""
    return (
        "parse_qwen_tool_calls",
        {
            "text": f"<tool_call><function=f><parameter=v>{value}</parameter></function>",
            "tokenizer": None,
            "tools": [
                {"type": "function", "function": {"name": "f", "parameters": schema}}
            ],
            "finish_reason": "stop",
        },
    )


def _string_param(spec, meta=None):
    schema = {"type": "object", "properties": {"v": {"type": "string", **spec}}}
    return schema if meta is None else {"$schema": meta, **schema}


DRAFT7 = "http://json-schema.org/draft-07/schema#"
DRAFT7_HTTPS = "https://json-schema.org/draft-07/schema#"
REF_WITH_SIBLING = {
    "type": "object",
    "definitions": {"s": {"type": "string"}},
    "properties": {"v": {"$ref": "#/definitions/s", "maxLength": 2}},
}


def _hermes(body, fn="_parse_hermes_tool_calls"):
    """A Hermes envelope holding ``body`` between two words of prose."""
    text = f"Hi <|tool_call_start|>{body}<|tool_call_end|> bye"
    if fn == "parse_tool_calls":
        return fn, {"text": text, "tokenizer": None, "tools": None}
    return fn, {"text": text}


# Inputs no corpus test feeds: how a recovered call is checked against its
# schema, Hermes keyword values outside the literal subset, and Hermes lists
# with an element ast.parse rejects.
EXTRA_CALLS = [
    _hermes("[write(a=lambda: 1), get_weather(city='\u30d1\u30ea')]"),
    _hermes("[write(a=f'ls {d}'), get_weather(city='x')]"),
    _hermes("[write(a=[x for x in y]), get_weather(city='x')]"),
    _hermes("write(a=(yield))"),
    _hermes("[f(a=(n := 3)), g(b=await x)]"),
    _hermes("[f(lambda: 1, b=2)]"),
    _hermes("[write(a=[x for x in y]), get_weather(city='x')]", "parse_tool_calls"),
    _hermes("[f(a=1 +), g(b=2)]"),
    _hermes("[f(x)\u00e9, g(a=1)]"),
    _hermes("[f(a=lambda x, y: x + y), g(b=2)]"),
    _hermes("[f(a=lambda: 1), g(b=1 +)]"),
    _hermes("[f(a=f'{x}'), g(b=2), h(c=1,, d=2)]"),
    _qwen_recovery(_string_param({"format": "email"}, DRAFT7), "not-an-email"),
    _qwen_recovery(
        _string_param(
            {"format": "date-time"}, "http://json-schema.org/draft-04/schema#"
        ),
        "nope",
    ),
    _qwen_recovery(_string_param({"maxLength": 2}, DRAFT7), "abc"),
    _qwen_recovery(_string_param({"maxLength": 2}, "https://example.com/meta"), "abc"),
    _qwen_recovery(_string_param({"format": "uri"}, "https://example.com/meta"), "x y"),
    _qwen_recovery(_string_param({"maxLength": 2}, None), "a"),
    _qwen_recovery({"$schema": DRAFT7, **REF_WITH_SIBLING}, "abc"),
    _qwen_recovery({"$schema": DRAFT7_HTTPS, **REF_WITH_SIBLING}, "abc"),
    _qwen_recovery(_string_param({"pattern": r"^\d+$"}), "\u0661\u0662\u0663"),
    _qwen_recovery(_string_param({"pattern": r"^\w+$"}), "h\u00e9llo"),
    _qwen_recovery(_string_param({"pattern": r"^(?P<n>a)(?P=n)$"}), "aa"),
    _qwen_recovery(_string_param({"pattern": r"^(?=.*\d)[a-z0-9]+$"}), "abc"),
    _qwen_recovery(_string_param({"pattern": r"^[a-z]+\Z"}), "abc"),
    _qwen_recovery({"$schema": None, **_string_param({"maxLength": 2})}, "a"),
]


def enc_out(v):
    """Encode a parser result; tool-call ids are random and left out."""
    from omlx.api.openai_models import ToolCall
    from omlx.api.tool_calling import ToolCallExtraction

    if isinstance(v, ToolCall):
        return {"$call": [v.function.name, v.function.arguments]}
    if isinstance(v, ToolCallExtraction):
        return {
            "cleaned_text": v.cleaned_text,
            "tool_calls": enc_out(v.tool_calls),
            "cleaned_thinking": v.cleaned_thinking,
            "tool_calls_from_thinking": v.tool_calls_from_thinking,
            "parse_errors": list(v.parse_errors),
        }
    if isinstance(v, list):
        return [enc_out(x) for x in v]
    if isinstance(v, tuple):
        return {"$tuple": [enc_out(x) for x in v]}
    return enc(v)


def enc_arg(name, value):
    if name == "tokenizer":
        return capture_tokenizer(value)
    if name == "tool_calls":
        return [enc_out(c) for c in value] if isinstance(value, list) else enc(value)
    return enc(value)


def dec_arg(name, wire, native):
    from omlx.api.openai_models import FunctionCall, ToolCall

    if name == "tokenizer":
        return rebuild_tokenizer(wire, native)
    if name == "tool_calls" and isinstance(wire, list):
        return [
            ToolCall(
                id="call_0",
                type="function",
                function=FunctionCall(name=c["$call"][0], arguments=c["$call"][1]),
            )
            for c in wire
        ]
    return dec(wire)


def record_tool_calls():
    import omlx.api.tool_calling as tc

    originals = {name: getattr(tc, name) for name in FUNCS}
    k2 = K2Hook()
    raw = []
    dropped = {}

    def wrap(name):
        orig = originals[name]
        sig = inspect.signature(orig)

        def wrapper(*args, **kwargs):
            if depth():
                return orig(*args, **kwargs)
            _state.depth = 1
            try:
                try:
                    bound = sig.bind(*args, **kwargs)
                    rec = {
                        "fn": name,
                        "args": {k: enc_arg(k, v) for k, v in bound.arguments.items()},
                    }
                except UnsupportedError as exc:
                    dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                    return orig(*args, **kwargs)
                tok = bound.arguments.get("tokenizer")
                native, k2_log = [], []
                rec["native"], rec["k2"] = native, k2_log
                raw.append(rec)
                k2.log_into(k2_log)
                real = getattr(tok, "tool_parser", None) if tok is not None else None
                swapped = False
                if callable(real):
                    try:
                        tok.tool_parser = Logged(real, native)
                        swapped = True
                    except Exception:
                        rec["unsupported"] = True
                try:
                    return orig(*args, **kwargs)
                finally:
                    if swapped:
                        tok.tool_parser = real
                    k2.restore()
            finally:
                _state.depth = 0

        return wrapper

    def install():
        for name in FUNCS:
            setattr(tc, name, wrap(name))

    def uninstall():
        for name in FUNCS:
            setattr(tc, name, originals[name])

    run_corpus(CORPUS, install, uninstall)
    install()
    try:
        for name, kwargs in EXTRA_CALLS:
            with contextlib.suppress(Exception):
                getattr(tc, name)(**kwargs)
    finally:
        uninstall()
    logging.disable(logging.CRITICAL)

    out = []
    for rec in raw:
        if rec.pop("unsupported", False):
            dropped["tokenizer setattr"] = dropped.get("tokenizer setattr", 0) + 1
            continue
        try:
            args = {k: dec_arg(k, w, rec["native"]) for k, w in rec["args"].items()}
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        k2.replay(rec["k2"])
        try:
            result = {"out": enc_out(originals[rec["fn"]](**args))}
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        except Exception as exc:
            result = {"raises": error_name(exc)}
        finally:
            k2.restore()
        if rec["fn"] == "_remap_tool_call_names":
            result["tool_calls_after"] = enc_out(args["tool_calls"])
        if isinstance(args.get("parse_errors"), list):
            result["parse_errors_after"] = list(args["parse_errors"])
        rec.update(result)
        out.append(rec)
    return keep_small(out, dropped), dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    records, dropped = record_tool_calls()
    by_fn = {}
    for rec in records:
        by_fn.setdefault(rec.pop("fn"), []).append(rec)
    for name in FUNCS:
        write_jsonl(opts.out / "tool_calls" / f"{name}.jsonl", by_fn.get(name, []))
    print(
        json.dumps(
            {
                "records": {k: len(v) for k, v in sorted(by_fn.items())},
                "dropped": dropped,
            },
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
