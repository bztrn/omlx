// SPDX-License-Identifier: Apache-2.0
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#include "batch.h"
#include "error.h"
#include "llama.h"
#include "omlx_engine.h"

namespace mx = mlx::core;
using omlx::Error;

struct omlx_engine {
  explicit omlx_engine(omlx::LlamaModel m)
      : thread(std::this_thread::get_id()), model(std::move(m)), batch(model) {}

  std::thread::id thread;
  omlx::LlamaModel model;
  omlx::DecodeBatch batch;
  std::unordered_map<uint64_t, omlx_seq*> rows;
  uint64_t next_uid = 0;
  size_t live_seqs = 0;
  std::vector<omlx::StepEvent> events;
};

struct omlx_seq {
  omlx_engine* engine;
  omlx::SeqState state;
  bool attached = false;
};

namespace {

template <typename T>
void require_struct(const T* p, const char* what) {
  if (!p) throw Error(OMLX_E_INVALID, std::string(what) + " is null");
  if (p->struct_size < sizeof(T)) {
    throw Error(OMLX_E_INVALID, std::string(what) + " has a struct_size that is too small");
  }
}

void require(bool ok, const char* message) {
  if (!ok) throw Error(OMLX_E_INVALID, message);
}

void require_thread(const omlx_engine* engine) {
  if (!engine) throw Error(OMLX_E_INVALID, "engine is null");
  if (engine->thread != std::this_thread::get_id()) {
    throw Error(OMLX_E_WRONG_THREAD, "called from a thread that is not the engine thread");
  }
}

void require_detached(const omlx_seq* seq) {
  if (!seq) throw Error(OMLX_E_INVALID, "sequence is null");
  require_thread(seq->engine);
  require(!seq->attached, "sequence is in the decode batch");
}

uint32_t dtype_code(mx::Dtype dtype) {
  if (dtype == mx::float16) return OMLX_DTYPE_FLOAT16;
  if (dtype == mx::bfloat16) return OMLX_DTYPE_BFLOAT16;
  return OMLX_DTYPE_FLOAT32;
}

uint32_t cache_tokens(const omlx_seq* seq) {
  return seq->state.cache.empty() ? 0u : static_cast<uint32_t>(seq->state.cache.front().offset);
}

std::vector<omlx::LayerCache*> layer_pointers(std::vector<omlx::KVCache>& caches) {
  std::vector<omlx::LayerCache*> out;
  for (omlx::KVCache& c : caches) out.push_back(&c);
  return out;
}

void ensure_cache(omlx_seq* seq) {
  if (seq->state.cache.empty()) {
    seq->state.cache.resize(static_cast<size_t>(seq->engine->model.config().num_hidden_layers));
  }
}

}  // namespace

extern "C" {

uint32_t omlx_abi_version(void) { return OMLX_ENGINE_ABI_VERSION; }

const char* omlx_last_error(void) { return omlx::last_error(); }

omlx_status omlx_rt_init(const omlx_rt_config* cfg) {
  return omlx::guard([&] {
    require_struct(cfg, "omlx_rt_config");
    if (cfg->memory_limit_bytes) mx::set_memory_limit(cfg->memory_limit_bytes);
    if (cfg->cache_limit_bytes) mx::set_cache_limit(cfg->cache_limit_bytes);
  });
}

omlx_status omlx_rt_memory(omlx_memory_stats* out) {
  return omlx::guard([&] {
    require_struct(out, "omlx_memory_stats");
    out->active_bytes = mx::get_active_memory();
    out->cache_bytes = mx::get_cache_memory();
    out->peak_bytes = mx::get_peak_memory();
  });
}

omlx_status omlx_engine_load(const omlx_load_params* params, omlx_engine** out) {
  return omlx::guard([&] {
    require_struct(params, "omlx_load_params");
    require(params->model_dir != nullptr, "model_dir is null");
    require(out != nullptr, "out is null");
    *out = new omlx_engine(omlx::LlamaModel::load(params->model_dir));
  });
}

omlx_status omlx_engine_describe(const omlx_engine* engine, omlx_engine_info* out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_struct(out, "omlx_engine_info");
    const omlx::LlamaConfig& c = engine->model.config();
    mx::Dtype dtype = engine->model.dtype();
    out->vocab_size = static_cast<uint32_t>(c.vocab_size);
    out->num_layers = static_cast<uint32_t>(c.num_hidden_layers);
    out->hidden_size = static_cast<uint32_t>(c.hidden_size);
    out->num_kv_heads = static_cast<uint32_t>(c.num_key_value_heads);
    out->head_dim = static_cast<uint32_t>(c.head_dim);
    out->kv_dtype = dtype_code(dtype);
    out->reserved = 0;
    out->kv_bytes_per_token = 2ull * static_cast<uint64_t>(c.num_hidden_layers) *
                              static_cast<uint64_t>(c.num_key_value_heads) *
                              static_cast<uint64_t>(c.head_dim) * dtype.size();
  });
}

omlx_status omlx_engine_free(omlx_engine* engine) {
  return omlx::guard([&] {
    require_thread(engine);
    require(engine->live_seqs == 0, "sequences of this engine are still alive");
    delete engine;
  });
}

omlx_status omlx_seq_new(omlx_engine* engine, const omlx_seq_params* params, omlx_seq** out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_struct(params, "omlx_seq_params");
    require(out != nullptr, "out is null");
    require(params->max_tokens > 0, "max_tokens must be greater than 0");
    require(params->temperature >= 0.0f, "temperature must not be negative");
    require(params->n_stop_tokens == 0 || params->stop_tokens != nullptr, "stop_tokens is null");
    auto seq = new omlx_seq{engine, {}, false};
    seq->state.max_tokens = params->max_tokens;
    seq->state.temperature = params->temperature;
    seq->state.stop_tokens.assign(params->stop_tokens,
                                  params->stop_tokens + params->n_stop_tokens);
    if (params->temperature > 0.0f) seq->state.key = mx::random::key(params->seed);
    engine->live_seqs += 1;
    *out = seq;
  });
}

omlx_status omlx_seq_free(omlx_seq* seq) {
  return omlx::guard([&] {
    require_detached(seq);
    seq->engine->live_seqs -= 1;
    delete seq;
  });
}

omlx_status omlx_prefill(omlx_seq* seq, const uint32_t* tokens, size_t n_tokens,
                         omlx_prefill_result* out) {
  return omlx::guard([&] {
    require_detached(seq);
    require_struct(out, "omlx_prefill_result");
    require(tokens != nullptr && n_tokens > 0, "prefill needs at least one token");
    const uint32_t vocab = static_cast<uint32_t>(seq->engine->model.config().vocab_size);
    for (size_t i = 0; i < n_tokens; ++i) require(tokens[i] < vocab, "token is out of range");
    if (n_tokens > static_cast<size_t>(INT32_MAX) - cache_tokens(seq)) {
      throw Error(OMLX_E_OVERFLOW, "sequence is too long");
    }
    ensure_cache(seq);
    auto input = mx::array(tokens, {1, static_cast<int>(n_tokens)}, mx::uint32);
    auto logits = seq->engine->model.forward(input, layer_pointers(seq->state.cache));
    std::vector<mx::array> state;
    for (const omlx::KVCache& c : seq->state.cache) {
      state.push_back(*c.keys);
      state.push_back(*c.values);
    }
    mx::eval(state);
    out->cache_tokens = cache_tokens(seq);
  });
}

omlx_status omlx_batch_insert(omlx_engine* engine, omlx_seq* seq, uint32_t last_token,
                              uint64_t* uid_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require_detached(seq);
    require(seq->engine == engine, "sequence belongs to another engine");
    require(uid_out != nullptr, "uid_out is null");
    require(last_token < static_cast<uint32_t>(engine->model.config().vocab_size),
            "token is out of range");
    ensure_cache(seq);
    uint64_t uid = engine->next_uid;
    engine->batch.insert(uid, &seq->state, last_token);
    engine->next_uid += 1;
    engine->rows.emplace(uid, seq);
    seq->attached = true;
    *uid_out = uid;
  });
}

omlx_status omlx_decode_step(omlx_engine* engine, omlx_token_event* out, size_t cap,
                             size_t* n_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require(n_out != nullptr, "n_out is null");
    size_t rows = engine->batch.size();
    *n_out = rows;
    if (cap < rows) throw Error(OMLX_E_OVERFLOW, "event buffer is smaller than the batch");
    require(out != nullptr || rows == 0, "out is null");
    engine->batch.step(engine->events);
    for (size_t i = 0; i < engine->events.size(); ++i) {
      const omlx::StepEvent& e = engine->events[i];
      out[i] = omlx_token_event{sizeof(omlx_token_event), e.token, e.uid, e.finish,
                                e.cache_tokens, e.logprobs};
      if (e.finish != OMLX_FINISH_NONE) {
        auto row = engine->rows.find(e.uid);
        row->second->attached = false;
        engine->rows.erase(row);
      }
    }
  });
}

omlx_status omlx_batch_remove(omlx_engine* engine, uint64_t uid, omlx_seq** detached_out) {
  return omlx::guard([&] {
    require_thread(engine);
    require(detached_out != nullptr, "detached_out is null");
    auto row = engine->rows.find(uid);
    require(row != engine->rows.end(), "uid is not in the decode batch");
    engine->batch.remove(uid);
    row->second->attached = false;
    *detached_out = row->second;
    engine->rows.erase(row);
  });
}

}  // extern "C"
