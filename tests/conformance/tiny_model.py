# SPDX-License-Identifier: Apache-2.0
"""Builder for the tiny random llama checkpoint used by conformance tests."""

import json
from dataclasses import asdict
from pathlib import Path

import mlx.core as mx
import numpy as np
from mlx.utils import tree_flatten
from mlx_lm.models import llama
from tokenizers import Tokenizer, decoders, models, pre_tokenizers

MODEL_ID = "tiny-llama"

SPECIAL_TOKENS = (
    "<|pad|>",
    "<|bos|>",
    "<|eos|>",
    "<|unk|>",
    "<|system|>",
    "<|user|>",
    "<|assistant|>",
    "<|end|>",
)
WORDS = [
    "alpha",
    "bravo",
    "charlie",
    "delta",
    "echo",
    "foxtrot",
    "golf",
    "hotel",
    "india",
    "juliett",
    "kilo",
    "lima",
    "mike",
    "november",
    "oscar",
    "papa",
    "quebec",
    "romeo",
    "sierra",
    "tango",
    "uniform",
    "victor",
    "whiskey",
    "xray",
    "yankee",
    "zulu",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "hello",
    "world",
    "you",
    "are",
    "a",
    "helpful",
    "assistant",
    "the",
    "quick",
    "brown",
    "fox",
    "jumps",
    "over",
    "lazy",
    "dog",
    "say",
    "count",
    "to",
    "and",
    "please",
    "tell",
    "me",
    "what",
    "is",
    "this",
    "that",
]

CHAT_TEMPLATE = (
    "{{ bos_token }}"
    "{% for message in messages %}"
    "<|{{ message['role'] }}|> {{ message['content'] }} <|end|> "
    "{% endfor %}"
    "{% if add_generation_prompt %}<|assistant|>{% endif %}"
)


def model_args() -> llama.ModelArgs:
    """Return the architecture of the tiny model."""
    return llama.ModelArgs(
        model_type="llama",
        hidden_size=64,
        num_hidden_layers=2,
        intermediate_size=128,
        num_attention_heads=4,
        num_key_value_heads=2,
        rms_norm_eps=1e-5,
        vocab_size=len(SPECIAL_TOKENS) + len(WORDS),
        max_position_embeddings=2048,
        tie_word_embeddings=False,
    )


def build_tokenizer() -> Tokenizer:
    """Return the synthetic word-level tokenizer."""
    vocabulary = {token: i for i, token in enumerate((*SPECIAL_TOKENS, *WORDS))}
    tokenizer = Tokenizer(models.WordLevel(vocabulary, unk_token="<|unk|>"))
    tokenizer.pre_tokenizer = pre_tokenizers.WhitespaceSplit()
    tokenizer.decoder = decoders.WordPiece(prefix="##", cleanup=False)
    tokenizer.add_special_tokens(list(SPECIAL_TOKENS))
    return tokenizer


def build_tiny_model(models_dir: Path, seed: int = 0) -> Path:
    """Write the tiny checkpoint under ``models_dir`` and return its folder."""
    folder = Path(models_dir) / MODEL_ID
    folder.mkdir(parents=True, exist_ok=True)
    args = model_args()
    # numpy draws the weights so the bytes do not depend on the MLX device.
    rng = np.random.Generator(np.random.PCG64(seed))
    weights = {}
    for name, parameter in tree_flatten(llama.Model(args).parameters()):
        if name.endswith("norm.weight"):
            values = np.ones(parameter.shape, dtype=np.float32)
        else:
            scale = np.float32(parameter.shape[-1] ** -0.5)
            values = rng.standard_normal(parameter.shape, dtype=np.float32) * scale
        weights[name] = values
    # Zero logits for the special tokens keep greedy decoding on plain words.
    weights["lm_head.weight"][: len(SPECIAL_TOKENS)] = 0
    mx.save_safetensors(
        str(folder / "model.safetensors"),
        {name: mx.array(values) for name, values in weights.items()},
    )
    config = {k: v for k, v in asdict(args).items() if v is not None}
    config["eos_token_id"] = SPECIAL_TOKENS.index("<|eos|>")
    config["bos_token_id"] = SPECIAL_TOKENS.index("<|bos|>")
    (folder / "config.json").write_text(
        json.dumps(config, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    build_tokenizer().save(str(folder / "tokenizer.json"))
    tokenizer_config = {
        "tokenizer_class": "PreTrainedTokenizerFast",
        "bos_token": "<|bos|>",
        "eos_token": "<|eos|>",
        "pad_token": "<|pad|>",
        "unk_token": "<|unk|>",
        "chat_template": CHAT_TEMPLATE,
        "clean_up_tokenization_spaces": False,
    }
    (folder / "tokenizer_config.json").write_text(
        json.dumps(tokenizer_config, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return folder
