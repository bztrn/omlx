# SPDX-License-Identifier: Apache-2.0
"""The committed engine goldens equal a fresh run of the mlx-lm oracle."""

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
EXTRACTOR = REPO / "tests" / "conformance" / "extract" / "engine_oracle.py"
GOLDENS = REPO / "tests" / "conformance" / "goldens" / "unit" / "engine"

EXPECTED_FILES = [
    "batch.jsonl",
    "greedy.jsonl",
    "logits.jsonl",
    "model/config.json",
    "model/model.safetensors",
    "model_untied/config.json",
    "model_untied/model.safetensors",
    "sampled.jsonl",
]


def _files(root: Path) -> list[str]:
    return sorted(
        p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()
    )


def _records(name: str) -> list[dict]:
    return [json.loads(line) for line in (GOLDENS / name).read_text().splitlines()]


def test_committed_goldens_match_a_fresh_extraction(tmp_path):
    # A subprocess keeps mlx-lm unpatched: importing omlx replaces its batch classes.
    subprocess.run(
        [sys.executable, str(EXTRACTOR), "--out", str(tmp_path)], check=True, cwd=REPO
    )
    assert _files(GOLDENS) == EXPECTED_FILES
    assert _files(tmp_path) == EXPECTED_FILES
    for name in EXPECTED_FILES:
        assert (tmp_path / name).read_bytes() == (GOLDENS / name).read_bytes(), name


def test_batch_trace_exercises_staggered_insert_remove_stop_and_length():
    records = _records("batch.jsonl")
    sequences = [r for r in records if r["record"] == "sequence"]
    calls = [r for r in records if r["record"] == "call"]
    assert [s["uid"] for s in sequences] == [0, 1, 2, 3, 4]
    assert [len(s["prompt"]) for s in sequences] == [9, 1, 14, 5, 20]
    assert [s["stop_tokens"] for s in sequences] == [[], [], [], [0], []]
    assert [c["call"] for c in calls] == list(range(84))
    assert {c["call"]: c["insert"] for c in calls if c["insert"]} == {
        0: [0],
        3: [1],
        7: [2],
        45: [3],
        46: [4],
    }
    assert {c["call"]: c["remove"] for c in calls if c["remove"]} == {40: [2]}
    finishes = {
        (c["call"], e["uid"]): e["finish"]
        for c in calls
        for e in c["events"]
        if e["finish"]
    }
    assert finishes == {
        (33, 1): "length",
        (55, 3): "stop",
        (58, 4): "length",
        (80, 0): "length",
    }
    assert sum(1 for c in calls if c["events"]) == 80
    assert max(len(c["events"]) for c in calls) == 3
    assert calls[-1]["events"] == []


def test_single_sequence_goldens_have_the_recorded_shape():
    (greedy,) = _records("greedy.jsonl")
    assert greedy["prompt"] == [1, 5, 9, 2, 33, 7]
    assert greedy["tokens"][:10] == [3, 63, 59, 29, 6, 52, 48, 53, 18, 7]
    assert (len(greedy["tokens"]), greedy["finish"]) == (80, "length")
    assert [len(row) for row in greedy["logprobs"]] == [64, 64, 64, 64]

    (sampled,) = _records("sampled.jsonl")
    assert (sampled["seed"], sampled["temperature"]) == (1234, 0.8)
    assert sampled["tokens"][:8] == [37, 57, 13, 52, 56, 0, 5, 47]
    assert len(sampled["tokens"]) == 40

    logits = _records("logits.jsonl")
    assert [(r["model"], r["case"]) for r in logits] == [
        ("model", "prefill"),
        ("model", "decode"),
        ("model_untied", "prefill"),
        ("model_untied", "decode"),
    ]
    assert [len(r["logits"]) for r in logits if r["case"] == "prefill"] == [64, 48]
    assert [len(r["steps"]) for r in logits if r["case"] == "decode"] == [8, 8]
