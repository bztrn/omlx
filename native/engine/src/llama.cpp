// SPDX-License-Identifier: Apache-2.0
#include "llama.h"

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <sstream>
#include <unordered_map>

#include "error.h"

namespace omlx {

namespace {

using WeightMap = std::unordered_map<std::string, mx::array>;

int required_int(const json::Value& doc, const char* key) {
  const json::Value* v = doc.find(key);
  if (!v) throw Error(OMLX_E_INVALID, std::string("config.json: missing ") + key);
  double n = v->as_number();
  if (n < 1.0 || n > 1e9 || n != std::floor(n)) {
    throw Error(OMLX_E_INVALID, std::string("config.json: bad value for ") + key);
  }
  return static_cast<int>(n);
}

int optional_int(const json::Value& doc, const char* key, int fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return required_int(doc, key);
}

bool optional_bool(const json::Value& doc, const char* key, bool fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return v->as_bool();
}

float optional_float(const json::Value& doc, const char* key, float fallback) {
  const json::Value* v = doc.find(key);
  if (!v || v->is_null()) return fallback;
  return static_cast<float>(v->as_number());
}

std::string read_file(const std::filesystem::path& path) {
  std::ifstream in(path, std::ios::binary);
  if (!in) throw Error(OMLX_E_INVALID, "cannot read " + path.string());
  std::ostringstream out;
  out << in.rdbuf();
  return out.str();
}

std::string dtype_name(mx::Dtype dtype) {
  std::ostringstream out;
  out << dtype;
  return out.str();
}

mx::array take_weight(WeightMap& weights, const std::string& name, const mx::Shape& shape) {
  auto it = weights.find(name);
  if (it == weights.end()) throw Error(OMLX_E_INVALID, "missing weight " + name);
  if (it->second.shape() != shape) {
    throw Error(OMLX_E_INVALID, "weight " + name + " has an unexpected shape");
  }
  mx::array out = it->second;
  weights.erase(it);
  return out;
}

// The KV cache dtype follows type promotion over all weights, so describe and
// restore stay true only while every weight has the embedding dtype.
mx::array take_weight(WeightMap& weights, const std::string& name, const mx::Shape& shape,
                      mx::Dtype dtype) {
  mx::array out = take_weight(weights, name, shape);
  if (out.dtype() != dtype) {
    throw Error(OMLX_UNSUPPORTED, "weight " + name + " is " + dtype_name(out.dtype()) +
                                      " but the embedding is " + dtype_name(dtype));
  }
  return out;
}

nn::Linear take_linear(WeightMap& weights, const std::string& prefix, int out_dims,
                       int in_dims, bool bias, mx::Dtype dtype) {
  nn::Linear layer{take_weight(weights, prefix + ".weight", {out_dims, in_dims}, dtype),
                   std::nullopt};
  if (bias) layer.bias = take_weight(weights, prefix + ".bias", {out_dims}, dtype);
  return layer;
}

}  // namespace

LlamaConfig LlamaConfig::from_json(const json::Value& doc) {
  const json::Value* type = doc.find("model_type");
  if (!type) throw Error(OMLX_E_INVALID, "config.json: missing model_type");
  if (type->as_string() != "llama") {
    throw Error(OMLX_UNSUPPORTED, "model_type " + type->as_string() + " is not supported");
  }
  if (doc.find("quantization")) {
    throw Error(OMLX_UNSUPPORTED, "quantized weights are not supported");
  }

  LlamaConfig c;
  c.hidden_size = required_int(doc, "hidden_size");
  c.num_hidden_layers = required_int(doc, "num_hidden_layers");
  c.intermediate_size = required_int(doc, "intermediate_size");
  c.num_attention_heads = required_int(doc, "num_attention_heads");
  c.vocab_size = required_int(doc, "vocab_size");
  const json::Value* eps = doc.find("rms_norm_eps");
  if (!eps) throw Error(OMLX_E_INVALID, "config.json: missing rms_norm_eps");
  c.rms_norm_eps = static_cast<float>(eps->as_number());
  c.num_key_value_heads = optional_int(doc, "num_key_value_heads", c.num_attention_heads);
  c.head_dim = optional_int(doc, "head_dim", c.hidden_size / c.num_attention_heads);
  c.rope_theta = optional_float(doc, "rope_theta", 10000.0f);
  c.rope_traditional = optional_bool(doc, "rope_traditional", false);
  c.tie_word_embeddings = optional_bool(doc, "tie_word_embeddings", true);
  c.attention_bias = optional_bool(doc, "attention_bias", false);
  c.mlp_bias = optional_bool(doc, "mlp_bias", false);

  if (c.num_attention_heads % c.num_key_value_heads != 0) {
    throw Error(OMLX_E_INVALID,
                "config.json: num_attention_heads is not a multiple of num_key_value_heads");
  }
  if (c.head_dim % 2 != 0) throw Error(OMLX_E_INVALID, "config.json: head_dim must be even");

  if (const json::Value* types = doc.find("layer_types"); types && !types->is_null()) {
    for (const json::Value& t : types->as_array()) {
      if (t.as_string() != "full_attention") {
        throw Error(OMLX_UNSUPPORTED, "layer type " + t.as_string() + " is not supported");
      }
    }
  }
  if (const json::Value* scaling = doc.find("rope_scaling"); scaling && !scaling->is_null()) {
    const json::Value* kind = scaling->find("type");
    if (!kind || kind->is_null()) kind = scaling->find("rope_type");
    std::string name = kind && !kind->is_null() ? kind->as_string() : "default";
    if (name == "linear") {
      const json::Value* factor = scaling->find("factor");
      if (!factor) throw Error(OMLX_E_INVALID, "config.json: rope_scaling has no factor");
      c.rope_scale = static_cast<float>(1.0 / factor->as_number());
    } else if (name != "default") {
      throw Error(OMLX_UNSUPPORTED, "rope_scaling type " + name + " is not supported");
    }
  }
  return c;
}

LlamaModel::LlamaModel(LlamaConfig config, nn::Embedding embed, std::vector<Block> blocks,
                       nn::RMSNorm norm, std::optional<nn::Linear> lm_head)
    : config_(config),
      embed_(std::move(embed)),
      blocks_(std::move(blocks)),
      norm_(std::move(norm)),
      lm_head_(std::move(lm_head)),
      rope_{config.head_dim, config.rope_traditional, config.rope_theta, config.rope_scale},
      scale_(static_cast<float>(std::pow(static_cast<double>(config.head_dim), -0.5))) {}

LlamaModel LlamaModel::load(const std::string& model_dir) {
  namespace fs = std::filesystem;
  fs::path dir(model_dir);
  const LlamaConfig c = LlamaConfig::from_json(json::parse(read_file(dir / "config.json")));

  std::vector<fs::path> files;
  for (const auto& entry : fs::directory_iterator(dir)) {
    std::string name = entry.path().filename().string();
    if (name.starts_with("model") && name.ends_with(".safetensors")) {
      files.push_back(entry.path());
    }
  }
  if (files.empty()) throw Error(OMLX_E_INVALID, "no model*.safetensors in " + model_dir);
  std::sort(files.begin(), files.end());

  WeightMap weights;
  std::vector<mx::array> loaded;
  for (const fs::path& file : files) {
    for (auto& [name, value] : mx::load_safetensors(file.string()).first) {
      if (name.find("self_attn.rotary_emb.inv_freq") != std::string::npos) continue;
      weights.insert_or_assign(name, value);
      loaded.push_back(value);
    }
  }
  mx::eval(loaded);
  if (c.tie_word_embeddings) weights.erase("lm_head.weight");

  const int h = c.hidden_size;
  const int q_dims = c.num_attention_heads * c.head_dim;
  const int kv_dims = c.num_key_value_heads * c.head_dim;
  nn::Embedding embed{take_weight(weights, "model.embed_tokens.weight", {c.vocab_size, h})};
  const mx::Dtype dtype = embed.weight.dtype();
  if (dtype != mx::float32 && dtype != mx::float16 && dtype != mx::bfloat16) {
    throw Error(OMLX_UNSUPPORTED, "weights must be float32, float16 or bfloat16");
  }
  std::vector<Block> blocks;
  for (int i = 0; i < c.num_hidden_layers; ++i) {
    std::string p = "model.layers." + std::to_string(i);
    blocks.push_back(Block{
        take_linear(weights, p + ".self_attn.q_proj", q_dims, h, c.attention_bias, dtype),
        take_linear(weights, p + ".self_attn.k_proj", kv_dims, h, c.attention_bias, dtype),
        take_linear(weights, p + ".self_attn.v_proj", kv_dims, h, c.attention_bias, dtype),
        take_linear(weights, p + ".self_attn.o_proj", h, q_dims, c.attention_bias, dtype),
        take_linear(weights, p + ".mlp.gate_proj", c.intermediate_size, h, c.mlp_bias, dtype),
        take_linear(weights, p + ".mlp.down_proj", h, c.intermediate_size, c.mlp_bias, dtype),
        take_linear(weights, p + ".mlp.up_proj", c.intermediate_size, h, c.mlp_bias, dtype),
        nn::RMSNorm{take_weight(weights, p + ".input_layernorm.weight", {h}, dtype),
                    c.rms_norm_eps},
        nn::RMSNorm{take_weight(weights, p + ".post_attention_layernorm.weight", {h}, dtype),
                    c.rms_norm_eps},
    });
  }
  nn::RMSNorm norm{take_weight(weights, "model.norm.weight", {h}, dtype), c.rms_norm_eps};
  std::optional<nn::Linear> lm_head;
  if (!c.tie_word_embeddings) {
    lm_head = take_linear(weights, "lm_head", c.vocab_size, h, false, dtype);
  }
  if (!weights.empty()) {
    throw Error(OMLX_E_INVALID, "unexpected weight " + weights.begin()->first);
  }
  return LlamaModel(c, std::move(embed), std::move(blocks), std::move(norm), std::move(lm_head));
}

mx::array LlamaModel::attention(const Block& block, const mx::array& x,
                                const AttentionMask& mask, LayerCache& cache) const {
  const int batch = x.shape(0);
  const int len = x.shape(1);
  auto split_heads = [&](const mx::array& a, int heads) {
    return mx::transpose(mx::reshape(a, {batch, len, heads, -1}), {0, 2, 1, 3});
  };
  auto queries = split_heads(block.q_proj(x), config_.num_attention_heads);
  auto keys = split_heads(block.k_proj(x), config_.num_key_value_heads);
  auto values = split_heads(block.v_proj(x), config_.num_key_value_heads);

  queries = cache.rope(rope_, queries);
  keys = cache.rope(rope_, keys);
  auto [all_keys, all_values] = cache.update_and_fetch(keys, values);

  auto out = mx::fast::scaled_dot_product_attention(queries, all_keys, all_values, scale_, -1,
                                                    mask.mode, mask.values);
  out = mx::reshape(mx::transpose(out, {0, 2, 1, 3}), {batch, len, -1});
  return block.o_proj(out);
}

mx::array LlamaModel::forward(const mx::array& tokens,
                              const std::vector<LayerCache*>& caches) const {
  auto h = embed_(tokens);
  AttentionMask mask = caches.front()->make_mask(tokens.shape(1));
  for (size_t i = 0; i < blocks_.size(); ++i) {
    const Block& b = blocks_[i];
    h = mx::add(h, attention(b, b.input_norm(h), mask, *caches[i]));
    auto n = b.post_attention_norm(h);
    h = mx::add(h, b.down_proj(mx::multiply(nn::silu(b.gate_proj(n)), b.up_proj(n))));
  }
  h = norm_(h);
  return lm_head_ ? (*lm_head_)(h) : embed_.as_linear(h);
}

}  // namespace omlx
