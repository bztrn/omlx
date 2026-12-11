# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for the thinking parser.

Records the top-level calls the thinking tests make to the functions of
``omlx/api/thinking.py`` and every ``ThinkingParser`` they drive, then
recomputes the outputs on clean reference code. Tokenizers are captured as
the answers the parser's helpers give for the strings it can ask about.
"""

import argparse
import inspect
import json
import logging
import sys
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from tool_calls import (  # noqa: E402
    GOLDEN_ROOT,
    MAX_CHUNKED_CHARS,
    MIN_CHUNKINGS,
    UnsupportedError,
    _state,
    chunkings,
    depth,
    enc,
    error_name,
    keep_small,
    run_corpus,
    write_jsonl,
)

CORPUS = [
    "tests/test_thinking.py",
    "tests/test_thinking_budget.py",
    "tests/test_thinking_toggle.py",
    "tests/test_output_parser.py",
    "tests/test_tool_calling.py",
]
FUNCS = [
    "normalize_think_tags",
    "extract_thinking",
    "prompt_opens_thinking",
    "final_turn_start",
    "leading_thinking_only",
]
_MISSING = object()


def capture_thinking_tokenizer(tok, prompt):
    """Answers of the thinking helpers for every string they may look up."""
    import omlx.api.thinking as th

    if tok is None:
        return None
    facts = {}
    for attr in ("think_start", "think_end", "name_or_path"):
        value = th._safe_tokenizer_attr(tok, attr, _MISSING)
        if value is _MISSING or value is None:
            continue
        if not isinstance(value, str):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        facts[attr] = value
    for attr in ("think_start_id", "think_end_id"):
        value = th._safe_tokenizer_attr(tok, attr)
        if value is not None and not isinstance(value, int):
            raise UnsupportedError(f"tokenizer.{attr} is {type(value).__name__}")
        facts[attr] = th._single_token_id(value)
    think_tag = facts.get("think_start") or th._OPEN_TAG
    tags = sorted({*th._TURN_START_TAGS, think_tag, th._CLOSE_TAG})
    facts["token_ids"] = {tag: th._convert_token_to_id(tok, tag) for tag in tags}
    texts = sorted(
        {
            facts.get("think_end") or th._CLOSE_TAG,
            *([prompt] if isinstance(prompt, str) else []),
        }
    )
    facts["encodings"] = [[t, th._encode_prompt_ids(tok, t)] for t in texts]
    return facts


def rebuild_thinking_tokenizer(facts):
    if facts is None:
        return None
    ids = facts["token_ids"]
    encodings = dict((t, e) for t, e in facts["encodings"])

    def convert_tokens_to_ids(token):
        if token not in ids:
            raise UnsupportedError("token id not captured")
        if ids[token] is None:
            raise KeyError(token)
        return ids[token]

    def encode(text, add_special_tokens=False):
        if text not in encodings:
            raise UnsupportedError("encoding not captured")
        if encodings[text] is None:
            raise ValueError(text)
        return list(encodings[text])

    tok = types.SimpleNamespace(
        convert_tokens_to_ids=convert_tokens_to_ids, encode=encode
    )
    for attr in (
        "think_start",
        "think_end",
        "name_or_path",
        "think_start_id",
        "think_end_id",
    ):
        if facts.get(attr) is not None:
            setattr(tok, attr, facts[attr])
    return tok


def record_thinking():
    import omlx.api.thinking as th

    originals = {name: getattr(th, name) for name in FUNCS}
    parser_cls = th.ThinkingParser
    raw, sessions, dropped = [], [], {}

    def wrap(name):
        orig = originals[name]
        sig = inspect.signature(orig)

        def wrapper(*args, **kwargs):
            if depth():
                return orig(*args, **kwargs)
            _state.depth = 1
            try:
                bound = sig.bind(*args, **kwargs)
                try:
                    rec = {"fn": name, "args": {}}
                    for key, value in bound.arguments.items():
                        if key == "tokenizer":
                            rec["args"][key] = capture_thinking_tokenizer(
                                value, bound.arguments.get("prompt")
                            )
                        elif key == "prompt_token_ids":
                            rec["args"][key] = (
                                None if value is None else [int(v) for v in value]
                            )
                        else:
                            rec["args"][key] = enc(value)
                    raw.append(rec)
                except UnsupportedError as exc:
                    dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                return orig(*args, **kwargs)
            finally:
                _state.depth = 0

        return wrapper

    class Recording(parser_cls):
        def __init__(self, start_in_thinking=False, leading_only=False):
            super().__init__(
                start_in_thinking=start_in_thinking, leading_only=leading_only
            )
            self._golden = None
            if not depth():
                self._golden = {
                    "start_in_thinking": bool(start_in_thinking),
                    "leading_only": bool(leading_only),
                    "ops": [],
                }
                sessions.append(self._golden)

        def feed(self, text):
            if self._golden is not None:
                self._golden["ops"].append({"op": "feed", "text": text})
            return parser_cls.feed(self, text)

        def finish(self, *, truncated=False, has_tool_calls=False):
            if self._golden is not None:
                self._golden["ops"].append(
                    {
                        "op": "finish",
                        "truncated": bool(truncated),
                        "has_tool_calls": bool(has_tool_calls),
                    }
                )
            return parser_cls.finish(
                self, truncated=truncated, has_tool_calls=has_tool_calls
            )

    def install():
        for name in FUNCS:
            setattr(th, name, wrap(name))
        th.ThinkingParser = Recording

    def uninstall():
        for name in FUNCS:
            setattr(th, name, originals[name])
        th.ThinkingParser = parser_cls

    run_corpus(CORPUS, install, uninstall)
    logging.disable(logging.CRITICAL)

    records = []
    for rec in raw:
        args = dict(rec["args"])
        try:
            if "tokenizer" in args:
                args["tokenizer"] = rebuild_thinking_tokenizer(args["tokenizer"])
            out = originals[rec["fn"]](**args)
            rec["out"] = enc(list(out) if isinstance(out, tuple) else out)
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        except Exception as exc:
            rec["raises"] = error_name(exc)
        records.append(rec)

    def replay(session, ops):
        parser = parser_cls(
            start_in_thinking=session["start_in_thinking"],
            leading_only=session["leading_only"],
        )
        out = []
        for op in ops:
            if op["op"] == "feed":
                result = parser.feed(op["text"])
            else:
                result = parser.finish(
                    truncated=op["truncated"], has_tool_calls=op["has_tool_calls"]
                )
            out.append({**op, "out": list(result)})
        return out

    recorded = [s for s in sessions if s["ops"]]
    for session in recorded:
        session["ops"] = replay(session, session["ops"])
    recorded = keep_small(recorded, dropped)

    # Derived cases: whole-text extraction of every session text, and the
    # final turn marker of every prompt the tokenizer cases tokenized.
    for session in recorded:
        text = "".join(op["text"] for op in session["ops"] if op["op"] == "feed")
        for truncated in (False, True):
            args = {
                "text": text,
                "truncated": truncated,
                "start_in_thinking": session["start_in_thinking"],
                "leading_only": session["leading_only"],
            }
            records.append(
                {
                    "fn": "extract_thinking",
                    "args": args,
                    "out": list(originals["extract_thinking"](**args)),
                }
            )
    for rec in list(records):
        facts = (
            rec["args"].get("tokenizer")
            if rec["fn"] == "prompt_opens_thinking"
            else None
        )
        if not facts:
            continue
        ids = rec["args"].get("prompt_token_ids")
        if ids is None:
            ids = dict(map(tuple, facts["encodings"])).get(rec["args"]["prompt"])
        if ids is None:
            continue
        args = {"tokenizer": facts, "prompt_token_ids": ids}
        out = originals["final_turn_start"](rebuild_thinking_tokenizer(facts), ids)
        records.append({"fn": "final_turn_start", "args": args, "out": out})
    records = keep_small(records, dropped)

    eligible = []
    for session in recorded:
        ops = session["ops"]
        feeds = 0
        while feeds < len(ops) and ops[feeds]["op"] == "feed":
            feeds += 1
        text = "".join(op["text"] for op in ops[:feeds])
        if (
            feeds
            and all(op["op"] != "feed" for op in ops[feeds:])
            and len(text) <= MAX_CHUNKED_CHARS
        ):
            eligible.append((session, text, ops[feeds:]))
    per = max(4, -(-MIN_CHUNKINGS // max(1, len(eligible))))
    chunked = []
    for index, (session, text, tail) in enumerate(eligible):
        for k, chunks in enumerate(chunkings(text, per, f"thinking:{index}")):
            ops = [{"op": "feed", "text": c} for c in chunks]
            ops += [{key: v for key, v in t.items() if key != "out"} for t in tail]
            chunked.append(
                {
                    "start_in_thinking": session["start_in_thinking"],
                    "leading_only": session["leading_only"],
                    "session": index,
                    "chunking": k,
                    "ops": replay(session, ops),
                }
            )
    return records, recorded, chunked, dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    records, sessions, chunked, dropped = record_thinking()
    by_fn = {}
    for rec in records:
        by_fn.setdefault(rec.pop("fn"), []).append(rec)
    for name in FUNCS:
        write_jsonl(opts.out / "thinking" / f"{name}.jsonl", by_fn.get(name, []))
    write_jsonl(opts.out / "thinking" / "parser_sessions.jsonl", sessions)
    write_jsonl(opts.out / "thinking" / "parser_chunkings.jsonl", chunked)
    print(
        json.dumps(
            {
                "records": {k: len(v) for k, v in sorted(by_fn.items())},
                "sessions": len(sessions),
                "chunkings": len(chunked),
                "dropped": dropped,
            },
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
