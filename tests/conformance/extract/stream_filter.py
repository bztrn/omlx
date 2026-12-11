# SPDX-License-Identifier: Apache-2.0
"""Record omlx-parse goldens for ToolCallStreamFilter.

Every filter the corpus tests construct becomes a session: its
configuration and the public calls made on it. Each session is replayed on
clean reference code, and sessions that only feed text and then finish are
replayed again over random chunkings of the same text.
"""

import argparse
import json
import logging
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from tool_calls import (  # noqa: E402
    CORPUS,
    GOLDEN_ROOT,
    MAX_CHUNKED_CHARS,
    MIN_CHUNKINGS,
    K2Hook,
    UnsupportedError,
    _state,
    capture_tokenizer,
    chunkings,
    depth,
    enc,
    error_name,
    keep_small,
    rebuild_tokenizer,
    run_corpus,
    write_jsonl,
)

METHODS = (
    "feed",
    "finish",
    "take_recovery_candidate",
    "recovery_candidate_is_payload",
    "take_completed_envelopes",
    "take_ordered_segments",
)
PROPERTIES = ("completed_envelope_overflowed", "envelope_open", "call_markup_seen")


def enc_result(value):
    from omlx.api.tool_calling import ToolCallStreamSegment

    if isinstance(value, list):
        return [enc_result(v) for v in value]
    if isinstance(value, ToolCallStreamSegment):
        return [value.kind, value.text]
    return enc(value)


def replay_ops(flt, ops, k2, k2_log):
    out = []
    for op in ops:
        k2.replay(k2_log)
        try:
            name = op["op"]
            if name in PROPERTIES:
                value = getattr(flt, name)
            elif name == "feed":
                value = flt.feed(op["text"])
            else:
                value = getattr(flt, name)()
            out.append({**op, "out": enc_result(value)})
        except UnsupportedError:
            raise
        except Exception as exc:
            out.append({**op, "raises": error_name(exc)})
        finally:
            k2.restore()
    return out


def record_sessions():
    import omlx.api.tool_calling as tc

    original = tc.ToolCallStreamFilter
    k2 = K2Hook()
    sessions = []
    dropped = {}

    class Recording(original):
        def __init__(self, tokenizer, **kwargs):
            super().__init__(tokenizer, **kwargs)
            self._golden = None
            if depth():
                return
            try:
                self._golden = {
                    "tokenizer": capture_tokenizer(tokenizer),
                    "tool_names": sorted(self._registered_tool_names),
                    "consume_dsml_separator": kwargs.get(
                        "consume_dsml_separator", True
                    ),
                    "capture_ordered_segments": kwargs.get(
                        "capture_ordered_segments", False
                    ),
                    "ops": [],
                    "k2": [],
                }
            except UnsupportedError as exc:
                dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                return
            sessions.append(self._golden)

    def method(name):
        def call(self, *args):
            if self._golden is None or depth():
                return getattr(original, name)(self, *args)
            op = {"op": name}
            if name == "feed":
                op["text"] = args[0]
            self._golden["ops"].append(op)
            _state.depth = 1
            k2.log_into(self._golden["k2"])
            try:
                return getattr(original, name)(self, *args)
            finally:
                k2.restore()
                _state.depth = 0

        return call

    def prop(name):
        def get(self):
            if self._golden is not None and not depth():
                self._golden["ops"].append({"op": name})
            return getattr(original, name).fget(self)

        return property(get)

    for name in METHODS:
        setattr(Recording, name, method(name))
    for name in PROPERTIES:
        setattr(Recording, name, prop(name))

    def install():
        tc.ToolCallStreamFilter = Recording

    def uninstall():
        tc.ToolCallStreamFilter = original

    run_corpus(CORPUS, install, uninstall)
    logging.disable(logging.CRITICAL)

    def build(session):
        tok = rebuild_tokenizer(session["tokenizer"], [])
        return original(
            tok,
            tools=session["tool_names"] or None,
            consume_dsml_separator=session["consume_dsml_separator"],
            capture_ordered_segments=session["capture_ordered_segments"],
        )

    recorded = []
    for session in sessions:
        if not session["ops"]:
            continue
        try:
            session["ops"] = replay_ops(
                build(session), session["ops"], k2, session["k2"]
            )
        except UnsupportedError as exc:
            dropped[str(exc)] = dropped.get(str(exc), 0) + 1
            continue
        recorded.append(session)
    recorded = keep_small(recorded, dropped)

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
        for k, chunks in enumerate(chunkings(text, per, f"stream_filter:{index}")):
            ops = [{"op": "feed", "text": c} for c in chunks] + [
                {"op": t["op"]} for t in tail
            ]
            try:
                replayed = replay_ops(build(session), ops, k2, session["k2"])
            except UnsupportedError as exc:
                dropped[str(exc)] = dropped.get(str(exc), 0) + 1
                continue
            chunked.append(
                {
                    **{k2_: v for k2_, v in session.items() if k2_ != "ops"},
                    "session": index,
                    "chunking": k,
                    "ops": replayed,
                }
            )
    return recorded, chunked, dropped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=GOLDEN_ROOT)
    opts = parser.parse_args()
    recorded, chunked, dropped = record_sessions()
    write_jsonl(opts.out / "stream_filter" / "sessions.jsonl", recorded)
    write_jsonl(opts.out / "stream_filter" / "chunkings.jsonl", chunked)
    print(
        json.dumps(
            {"sessions": len(recorded), "chunkings": len(chunked), "dropped": dropped},
            sort_keys=True,
        ),
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
