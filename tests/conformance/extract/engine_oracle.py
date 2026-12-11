# SPDX-License-Identifier: Apache-2.0
"""Record the mlx-lm reference for the native engine.

Builds two tiny random ``llama`` models and records, from the pinned mlx-lm,
single-sequence logits, greedy token ids, a staggered ``BatchGenerator`` run
and a seeded temperature run. The output is deterministic.

Usage: python tests/conformance/extract/engine_oracle.py --out DIR
"""

import argparse
import json
import struct
from pathlib import Path

import mlx.core as mx
import numpy as np
from mlx.utils import tree_flatten
from mlx_lm.generate import BatchGenerator, StopSequences
from mlx_lm.models import llama
from mlx_lm.models.cache import make_prompt_cache
from mlx_lm.utils import load_model

MODELS = {
    "model": {
        "seed": 4,
        "config": {
            "model_type": "llama",
            "hidden_size": 32,
            "num_hidden_layers": 2,
            "intermediate_size": 64,
            "num_attention_heads": 4,
            "num_key_value_heads": 2,
            "rms_norm_eps": 1e-05,
            "vocab_size": 64,
            "rope_theta": 10000.0,
            "tie_word_embeddings": True,
        },
    },
    "model_untied": {
        "seed": 1,
        "config": {
            "model_type": "llama",
            "hidden_size": 24,
            "num_hidden_layers": 1,
            "intermediate_size": 40,
            "num_attention_heads": 2,
            "head_dim": 8,
            "rms_norm_eps": 1e-06,
            "vocab_size": 48,
            "rope_theta": 500.0,
            "rope_traditional": True,
            "rope_scaling": {"type": "linear", "factor": 2.0},
            "attention_bias": True,
            "mlp_bias": True,
            "tie_word_embeddings": False,
        },
    },
}
WEIGHT_SCALE = 0.5
MIN_MARGIN = 5e-3

LOGITS_PROMPT = [3, 17, 42, 9, 9, 28, 45, 6, 33, 12, 40, 1]
LOGITS_DECODE_STEPS = 8
GREEDY_PROMPT = [1, 5, 9, 2, 33, 7]
GREEDY_MAX_TOKENS = 80
GREEDY_LOGPROB_STEPS = 4
SAMPLED_PROMPT = [8, 44, 13, 2, 57]
SAMPLED_TEMPERATURE = 0.8
SAMPLED_SEED = 1234
SAMPLED_TOKENS = 40

LONG_PROMPT = [7, 7, 7, 19, 2, 54, 36, 21, 10, 3, 3, 47, 29, 13, 58, 6, 40, 22, 9, 1]
BATCH_CALLS = 84
BATCH_SEQUENCES = [
    {"insert_before": 0, "prompt": [1, 5, 9, 2, 33, 7, 20, 41, 3], "max_tokens": 80},
    {"insert_before": 3, "prompt": [11], "max_tokens": 30},
    {
        "insert_before": 7,
        "prompt": [4, 8, 15, 16, 23, 42, 4, 8, 15, 16, 23, 42, 50, 2],
        "max_tokens": 100,
        "remove_before": 40,
    },
    {
        "insert_before": 45,
        "prompt": [62, 0, 31, 31, 5],
        "max_tokens": 100,
        "stop_after": 9,
    },
    {
        "insert_before": 46,
        "prompt": LONG_PROMPT,
        "max_tokens": 12,
    },
]


def _write_safetensors(path: Path, tensors: dict) -> None:
    header = {"__metadata__": {"format": "mlx"}}
    offset = 0
    for name in sorted(tensors):
        nbytes = tensors[name].nbytes
        header[name] = {
            "dtype": "F32",
            "shape": list(tensors[name].shape),
            "data_offsets": [offset, offset + nbytes],
        }
        offset += nbytes
    text = json.dumps(header, sort_keys=True, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 8)
    with open(path, "wb") as f:
        f.write(struct.pack("<Q", len(text)))
        f.write(text)
        for name in sorted(tensors):
            f.write(tensors[name].tobytes())


def build_model(out: Path, spec: dict) -> None:
    """Write config.json and model.safetensors for one tiny model."""
    out.mkdir(parents=True, exist_ok=True)
    model = llama.Model(llama.ModelArgs.from_dict(spec["config"]))
    rng = np.random.RandomState(spec["seed"])
    tensors = {}
    for name, value in sorted(tree_flatten(model.parameters())):
        noise = rng.standard_normal(value.shape).astype(np.float32)
        if name.endswith("norm.weight"):
            tensors[name] = (1.0 + 0.1 * noise).astype(np.float32)
        else:
            tensors[name] = (WEIGHT_SCALE * noise).astype(np.float32)
    _write_safetensors(out / "model.safetensors", tensors)
    (out / "config.json").write_text(
        json.dumps(spec["config"], indent=2, sort_keys=True) + "\n"
    )


def _floats(a: mx.array) -> list:
    return [float(x) for x in np.array(a, dtype=np.float32).reshape(-1)]


def _margin(scores: mx.array) -> float:
    top = np.sort(np.array(scores, dtype=np.float32).reshape(-1))[-2:]
    return float(top[1] - top[0])


def _check_margin(scores: mx.array, what: str) -> None:
    margin = _margin(scores)
    if margin < MIN_MARGIN:
        raise SystemExit(f"{what}: top-2 margin {margin} is below {MIN_MARGIN}")


def _prefilled_cache(model, tokens):
    cache = make_prompt_cache(model)
    if tokens:
        model(mx.array([tokens]), cache=cache)
        mx.eval([c.state for c in cache])
    return cache


def record_logits(name: str, model) -> list:
    """Raw logits of a full prompt and of cached single-token steps."""
    if max(LOGITS_PROMPT) >= model.args.vocab_size:
        raise SystemExit(f"{name}: LOGITS_PROMPT has a token outside the vocabulary")
    cache = make_prompt_cache(model)
    full = model(mx.array([LOGITS_PROMPT]), cache=cache)
    records = [
        {
            "model": name,
            "case": "prefill",
            "tokens": LOGITS_PROMPT,
            "logits": _floats(full[0, -1]),
        }
    ]
    cache = _prefilled_cache(model, LOGITS_PROMPT[:-1])
    token = LOGITS_PROMPT[-1]
    steps = []
    for _ in range(LOGITS_DECODE_STEPS):
        logits = model(mx.array([[token]]), cache=cache)[0, -1]
        _check_margin(logits, f"{name} decode logits")
        steps.append({"token": token, "logits": _floats(logits)})
        token = int(mx.argmax(logits))
    records.append(
        {
            "model": name,
            "case": "decode",
            "prefill": LOGITS_PROMPT[:-1],
            "steps": steps,
        }
    )
    return records


def record_greedy(name: str, model) -> dict:
    """Greedy ids of one sequence through BatchGenerator with external prefill."""
    generator = BatchGenerator(model, max_tokens=GREEDY_MAX_TOKENS)
    cache = _prefilled_cache(model, GREEDY_PROMPT[:-1])
    generator.insert([GREEDY_PROMPT[-1:]], caches=[cache])
    tokens, logprobs, finish = [], [], None
    while finish is None:
        _, responses = generator.next()
        for r in responses:
            _check_margin(r.logprobs, f"{name} greedy step {len(tokens)}")
            tokens.append(r.token)
            if len(logprobs) < GREEDY_LOGPROB_STEPS:
                logprobs.append(_floats(r.logprobs))
            finish = r.finish_reason
    generator.close()
    return {
        "model": name,
        "prompt": GREEDY_PROMPT,
        "max_tokens": GREEDY_MAX_TOKENS,
        "tokens": tokens,
        "finish": finish,
        "logprobs": logprobs,
    }


def record_sampled(name: str, model) -> dict:
    """Temperature sampling with an explicit key chain, one split per token."""
    cache = _prefilled_cache(model, SAMPLED_PROMPT[:-1])
    key = mx.random.key(SAMPLED_SEED)
    token = SAMPLED_PROMPT[-1]
    tokens = []
    for _ in range(SAMPLED_TOKENS):
        logits = model(mx.array([[token]]), cache=cache)[:, -1, :]
        logprobs = logits - mx.logsumexp(logits, axis=-1, keepdims=True)
        key, sub = mx.random.split(key)
        scaled = logprobs * (1.0 / SAMPLED_TEMPERATURE)
        sampled = mx.random.categorical(scaled, key=sub)
        _check_margin(
            scaled + mx.random.gumbel(scaled.shape, key=sub), f"{name} sampled"
        )
        token = int(sampled[0])
        tokens.append(token)
    return {
        "model": name,
        "prompt": SAMPLED_PROMPT,
        "temperature": SAMPLED_TEMPERATURE,
        "seed": SAMPLED_SEED,
        "tokens": tokens,
    }


def _stop_token(model, spec: dict) -> int:
    """The greedy token that the sequence emits at index ``stop_after``."""
    generator = BatchGenerator(model, max_tokens=spec["stop_after"] + 1)
    cache = _prefilled_cache(model, spec["prompt"][:-1])
    generator.insert([spec["prompt"][-1:]], caches=[cache])
    tokens = []
    while len(tokens) <= spec["stop_after"]:
        tokens.extend(r.token for r in generator.next()[1])
    generator.close()
    stop = tokens[spec["stop_after"]]
    if stop in tokens[: spec["stop_after"]]:
        raise SystemExit("stop token occurs before stop_after; change the prompt")
    return stop


def record_batch(name: str, model) -> list:
    """A BatchGenerator run with inserts and removes between calls to next()."""
    sequences = []
    for uid, spec in enumerate(BATCH_SEQUENCES):
        stop = [_stop_token(model, spec)] if "stop_after" in spec else []
        sequences.append(
            {
                "record": "sequence",
                "uid": uid,
                "prompt": spec["prompt"],
                "max_tokens": spec["max_tokens"],
                "stop_tokens": stop,
            }
        )
    generator = BatchGenerator(model)
    calls = []
    peak = 0
    for call in range(BATCH_CALLS):
        removed = [
            uid
            for uid, s in enumerate(BATCH_SEQUENCES)
            if s.get("remove_before") == call
        ]
        if removed:
            generator.remove(removed)
        inserted = [
            uid for uid, s in enumerate(BATCH_SEQUENCES) if s["insert_before"] == call
        ]
        for uid in inserted:
            seq = sequences[uid]
            cache = _prefilled_cache(model, seq["prompt"][:-1])
            (got,) = generator.insert(
                [seq["prompt"][-1:]],
                max_tokens=[seq["max_tokens"]],
                caches=[cache],
                stop_sequences=[StopSequences([[t] for t in seq["stop_tokens"]])],
            )
            if got != uid:
                raise SystemExit(f"BatchGenerator gave uid {got}, expected {uid}")
        _, responses = generator.next()
        events = []
        for r in responses:
            _check_margin(r.logprobs, f"{name} batch call {call} uid {r.uid}")
            events.append({"uid": r.uid, "token": r.token, "finish": r.finish_reason})
        peak = max(peak, len(events))
        calls.append(
            {
                "record": "call",
                "call": call,
                "remove": removed,
                "insert": inserted,
                "events": events,
            }
        )
    generator.close()
    finishes = {e["finish"] for c in calls for e in c["events"]}
    steps = sum(1 for c in calls if c["events"])
    if peak != 3 or steps < 64 or finishes != {None, "stop", "length"}:
        raise SystemExit(f"batch run is too weak: peak={peak} steps={steps} {finishes}")
    if calls[-1]["events"]:
        raise SystemExit("batch run did not drain; raise BATCH_CALLS")
    return sequences + calls


def _write_jsonl(path: Path, records: list) -> None:
    with open(path, "w") as f:
        for record in records:
            f.write(json.dumps(record, sort_keys=True) + "\n")


def extract(out: Path) -> None:
    """Write the models and every golden file under ``out``."""
    out.mkdir(parents=True, exist_ok=True)
    mx.set_default_device(mx.cpu)
    models = {}
    for name, spec in MODELS.items():
        build_model(out / name, spec)
        models[name], _ = load_model(out / name)
        mx.eval(models[name].parameters())
    logits = []
    for name, model in models.items():
        logits.extend(record_logits(name, model))
    _write_jsonl(out / "logits.jsonl", logits)
    _write_jsonl(out / "greedy.jsonl", [record_greedy("model", models["model"])])
    _write_jsonl(out / "sampled.jsonl", [record_sampled("model", models["model"])])
    _write_jsonl(out / "batch.jsonl", record_batch("model", models["model"]))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    extract(parser.parse_args().out)


if __name__ == "__main__":
    main()
