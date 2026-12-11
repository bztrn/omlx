// SPDX-License-Identifier: Apache-2.0
#include <cmath>
#include <filesystem>
#include <fstream>
#include <string>
#include <unordered_map>

#include "check.h"
#include "llama.h"

namespace mx = mlx::core;
using omlx::KVCache;
using omlx::LayerCache;
using omlx::LlamaConfig;
using omlx::LlamaModel;

static const char* kBase =
    "\"hidden_size\": 32, \"num_hidden_layers\": 2, \"intermediate_size\": 64,"
    " \"num_attention_heads\": 4, \"rms_norm_eps\": 1e-05, \"vocab_size\": 64";

static LlamaConfig config_of(const std::string& extra) {
  return LlamaConfig::from_json(omlx::json::parse("{" + std::string(kBase) + extra + "}"));
}

static void config_defaults_match_mlx_lm() {
  LlamaConfig c = config_of(", \"model_type\": \"llama\"");
  CHECK(c.num_key_value_heads == 4);
  CHECK(c.head_dim == 8);
  CHECK(c.rope_theta == 10000.0f);
  CHECK(c.rope_scale == 1.0f);
  CHECK(!c.rope_traditional);
  CHECK(c.tie_word_embeddings);
  CHECK(!c.attention_bias);
  CHECK(!c.mlp_bias);
}

static void config_reads_optional_fields() {
  LlamaConfig c = config_of(
      ", \"model_type\": \"llama\", \"num_key_value_heads\": 2, \"head_dim\": 6,"
      " \"rope_theta\": 500.0, \"rope_traditional\": true, \"tie_word_embeddings\": false,"
      " \"attention_bias\": true, \"mlp_bias\": true,"
      " \"rope_scaling\": {\"type\": \"linear\", \"factor\": 4.0},"
      " \"layer_types\": [\"full_attention\", \"full_attention\"]");
  CHECK(c.num_key_value_heads == 2);
  CHECK(c.head_dim == 6);
  CHECK(c.rope_theta == 500.0f);
  CHECK(c.rope_scale == 0.25f);
  CHECK(c.rope_traditional);
  CHECK(!c.tie_word_embeddings);
  CHECK(c.attention_bias);
  CHECK(c.mlp_bias);
}

static void config_rejects_what_the_decoder_cannot_run() {
  CHECK_THROWS(config_of(""), OMLX_E_INVALID);
  CHECK_THROWS(config_of(", \"model_type\": \"qwen3\""), OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"quantization\": {\"bits\": 4}"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\","
                         " \"layer_types\": [\"full_attention\", \"sliding_attention\"]"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"rope_scaling\": {\"type\": \"yarn\"}"),
               OMLX_UNSUPPORTED);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"num_key_value_heads\": 3"),
               OMLX_E_INVALID);
  CHECK_THROWS(config_of(", \"model_type\": \"llama\", \"head_dim\": 7"), OMLX_E_INVALID);
  CHECK_THROWS(LlamaConfig::from_json(omlx::json::parse(
                   "{\"model_type\": \"llama\", \"hidden_size\": 0}")),
               OMLX_E_INVALID);
}

static void load_rejects_a_directory_without_a_model() {
  CHECK_THROWS(LlamaModel::load(golden_path("does-not-exist")), OMLX_E_INVALID);
  CHECK_THROWS(LlamaModel::load(std::string(OMLX_GOLDEN_DIR)), OMLX_E_INVALID);
}

static std::vector<LayerCache*> pointers(std::vector<KVCache>& caches) {
  std::vector<LayerCache*> out;
  for (KVCache& c : caches) out.push_back(&c);
  return out;
}

static mx::array token_row(const std::vector<uint32_t>& tokens) {
  return mx::array(tokens.data(), {1, static_cast<int>(tokens.size())}, mx::uint32);
}

static double max_abs_diff(const mx::array& last_logits, const std::vector<float>& want) {
  mx::array flat = mx::reshape(last_logits, {-1});
  mx::eval(flat);
  CHECK(flat.size() == want.size());
  const float* got = flat.data<float>();
  double worst = 0.0;
  for (size_t i = 0; i < want.size(); ++i) {
    worst = std::max(worst, std::fabs(static_cast<double>(got[i]) - want[i]));
  }
  return worst;
}

static mx::array last_position(const mx::array& logits) {
  int len = logits.shape(1);
  return mx::slice(logits, {0, len - 1, 0}, {1, len, logits.shape(2)});
}

static void logits_match_mlx_lm() {
  size_t checked = 0;
  for (const auto& record : read_jsonl("logits.jsonl")) {
    LlamaModel model = LlamaModel::load(golden_path(record.find("model")->as_string()));
    std::vector<KVCache> caches(static_cast<size_t>(model.config().num_hidden_layers));
    if (record.find("case")->as_string() == "prefill") {
      auto logits = model.forward(token_row(tokens_of(*record.find("tokens"))), pointers(caches));
      CHECK(max_abs_diff(last_position(logits), floats_of(*record.find("logits"))) < 1e-4);
      CHECK(caches[0].offset == 12);
      ++checked;
      continue;
    }
    mx::eval(model.forward(token_row(tokens_of(*record.find("prefill"))), pointers(caches)));
    for (const auto& step : record.find("steps")->as_array()) {
      uint32_t token = static_cast<uint32_t>(step.find("token")->as_number());
      auto logits = model.forward(token_row({token}), pointers(caches));
      CHECK(max_abs_diff(logits, floats_of(*step.find("logits"))) < 1e-4);
      ++checked;
    }
  }
  CHECK(checked == 18);
}

static void sharded_weights_load_like_one_file() {
  namespace fs = std::filesystem;
  fs::path dir = fs::temp_directory_path() / "omlx-engine-sharded";
  fs::remove_all(dir);
  fs::create_directories(dir);
  fs::copy_file(golden_path("model/config.json"), dir / "config.json");
  std::ofstream(dir / "model.safetensors.index.json") << "{}";
  std::unordered_map<std::string, mx::array> first;
  std::unordered_map<std::string, mx::array> second;
  for (auto& [name, value] : mx::load_safetensors(golden_path("model/model.safetensors")).first) {
    (name.starts_with("model.layers.1.") ? second : first).insert_or_assign(name, value);
  }
  CHECK(first.size() == 11 && second.size() == 9);
  mx::save_safetensors((dir / "model-00001-of-00002.safetensors").string(), first);
  mx::save_safetensors((dir / "model-00002-of-00002.safetensors").string(), second);

  LlamaModel whole = LlamaModel::load(golden_path("model"));
  LlamaModel sharded = LlamaModel::load(dir.string());
  std::vector<uint32_t> prompt = {3, 17, 42, 9};
  std::vector<KVCache> a(2);
  std::vector<KVCache> b(2);
  auto want = whole.forward(token_row(prompt), pointers(a));
  auto got = sharded.forward(token_row(prompt), pointers(b));
  mx::eval({want, got});
  CHECK(mx::array_equal(want, got).item<bool>());
  fs::remove_all(dir);
}

int main() {
  config_defaults_match_mlx_lm();
  config_reads_optional_fields();
  config_rejects_what_the_decoder_cannot_run();
  load_rejects_a_directory_without_a_model();
  logits_match_mlx_lm();
  sharded_weights_load_like_one_file();
  std::puts("test_llama ok");
  return 0;
}
