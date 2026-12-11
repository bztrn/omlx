// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <string>
#include <vector>

#include "json.h"
#include "kv_cache.h"
#include "nn.h"

namespace omlx {

struct LlamaConfig {
  int hidden_size = 0;
  int num_hidden_layers = 0;
  int intermediate_size = 0;
  int num_attention_heads = 0;
  int num_key_value_heads = 0;
  int head_dim = 0;
  int vocab_size = 0;
  float rms_norm_eps = 0.0f;
  float rope_theta = 10000.0f;
  float rope_scale = 1.0f;
  bool rope_traditional = false;
  bool tie_word_embeddings = true;
  bool attention_bias = false;
  bool mlp_bias = false;

  /**
   * Reads a config.json document. Throws Error(OMLX_E_INVALID) for a missing
   * or malformed field and Error(OMLX_UNSUPPORTED) for a model this decoder
   * does not implement.
   */
  static LlamaConfig from_json(const json::Value& doc);
};

class LlamaModel {
 public:
  /** Loads config.json and model*.safetensors from a model directory. */
  static LlamaModel load(const std::string& model_dir);

  const LlamaConfig& config() const { return config_; }
  mx::Dtype dtype() const { return embed_.weight.dtype(); }

  /** Logits of shape [B, L, vocab] for int32 tokens [B, L]; one cache per layer. */
  mx::array forward(const mx::array& tokens, const std::vector<LayerCache*>& caches) const;

 private:
  struct Block {
    nn::Linear q_proj, k_proj, v_proj, o_proj;
    nn::Linear gate_proj, down_proj, up_proj;
    nn::RMSNorm input_norm, post_attention_norm;
  };

  LlamaModel(LlamaConfig config, nn::Embedding embed, std::vector<Block> blocks,
             nn::RMSNorm norm, std::optional<nn::Linear> lm_head);

  mx::array attention(const Block& block, const mx::array& x, const AttentionMask& mask,
                      LayerCache& cache) const;

  LlamaConfig config_;
  nn::Embedding embed_;
  std::vector<Block> blocks_;
  nn::RMSNorm norm_;
  std::optional<nn::Linear> lm_head_;
  nn::RoPE rope_;
  float scale_;
};

}  // namespace omlx
