# SPDX-License-Identifier: Apache-2.0
"""Tests for the tiny random llama checkpoint builder."""

import hashlib
import json

import mlx_lm
from mlx_lm.sample_utils import make_sampler

from tests.conformance.tiny_model import (
    MODEL_ID,
    SPECIAL_TOKENS,
    WORDS,
    build_tiny_model,
    build_tokenizer,
)

FILE_SHA256 = {
    "config.json": "bca2239f7484139a9c8e6295302d198a276c66593d30d1d792a67ce9616e2607",
    "model.safetensors": (
        "8b6684a877c81dd4ec0ebf37860c77dc0c02c032a4c6ffd57c4948825e896c9e"
    ),
    "tokenizer.json": (
        "5f6a467cd2eff0e003ac5b2fbf12395e0c1c58f4e566fd43d48f6d4dac4244f1"
    ),
    "tokenizer_config.json": (
        "d370f29bbaec858900dade47359031956613c6c0d38ea11cb076bef64b47d28c"
    ),
}
PROMPT = "<|bos|><|user|> hello world <|end|> <|assistant|>"
PROMPT_IDS = [1, 5, 44, 45, 7, 6]
GREEDY_IDS = [20, 68, 20, 20, 20, 10, 20, 10, 20, 20, 20, 56, 37, 10, 10, 49]
GREEDY_TEXT = (
    "mike this mike mike mike charlie mike charlie mike mike mike over three"
    " charlie charlie helpful"
)


def test_build_is_byte_identical_across_runs(tmp_path):
    folder = build_tiny_model(tmp_path / "a")
    again = build_tiny_model(tmp_path / "b")
    assert folder == tmp_path / "a" / MODEL_ID
    digests = {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(folder.iterdir())
    }
    assert digests == FILE_SHA256
    for name in FILE_SHA256:
        assert (again / name).read_bytes() == (folder / name).read_bytes()


def test_config_describes_a_plain_llama(tmp_path):
    config = json.loads((build_tiny_model(tmp_path) / "config.json").read_text())
    assert config["model_type"] == "llama"
    assert (config["hidden_size"], config["num_hidden_layers"]) == (64, 2)
    assert (config["num_attention_heads"], config["num_key_value_heads"]) == (4, 2)
    assert config["vocab_size"] == len(SPECIAL_TOKENS) + len(WORDS) == 70
    assert (config["bos_token_id"], config["eos_token_id"]) == (1, 2)


def test_tokenizer_round_trips_words():
    tokenizer = build_tokenizer()
    encoding = tokenizer.encode("hello world zulu", add_special_tokens=False)
    assert encoding.ids == [44, 45, 33]
    assert tokenizer.decode(encoding.ids) == "hello world zulu"
    assert tokenizer.encode("unknownword", add_special_tokens=False).ids == [3]


def test_mlx_lm_loads_and_decodes_greedily(tmp_path):
    model, tokenizer = mlx_lm.load(str(build_tiny_model(tmp_path)))
    messages = [{"role": "user", "content": "hello world"}]
    prompt = tokenizer.apply_chat_template(
        messages, add_generation_prompt=True, tokenize=False
    )
    assert prompt == PROMPT
    ids = tokenizer.encode(prompt, add_special_tokens=False)
    assert ids == PROMPT_IDS
    steps = list(
        mlx_lm.stream_generate(
            model, tokenizer, ids, max_tokens=16, sampler=make_sampler(temp=0.0)
        )
    )
    assert [step.token for step in steps] == GREEDY_IDS
    assert "".join(step.text for step in steps) == GREEDY_TEXT
    assert all(token >= len(SPECIAL_TOKENS) for token in GREEDY_IDS)
