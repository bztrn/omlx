// SPDX-License-Identifier: Apache-2.0
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <memory>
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

struct omlx_payload {
  std::vector<std::vector<uint8_t>> buffers;
  std::vector<std::string> names;
  std::vector<omlx_tensor_view> views;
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

omlx_status omlx_cache_extract(omlx_seq* seq, uint32_t tok_begin, uint32_t tok_end,
                               omlx_payload** out) {
  return omlx::guard([&] {
    require_detached(seq);
    require(out != nullptr, "out is null");
    uint32_t held = cache_tokens(seq);
    if (tok_end == OMLX_CACHE_END) tok_end = held;
    require(tok_begin < tok_end && tok_end <= held, "token range is outside the cache");
    int begin = static_cast<int>(tok_begin);
    int end = static_cast<int>(tok_end);

    std::vector<mx::array> parts;
    for (const omlx::KVCache& c : seq->state.cache) {
      for (const mx::array* a : {&*c.keys, &*c.values}) {
        parts.push_back(mx::contiguous(
            mx::slice(*a, {0, 0, begin, 0}, {1, a->shape(1), end, a->shape(3)})));
      }
    }
    mx::eval(parts);

    auto payload = std::make_unique<omlx_payload>();
    payload->buffers.reserve(parts.size());
    payload->names.reserve(parts.size());
    for (size_t i = 0; i < parts.size(); ++i) {
      const mx::array& a = parts[i];
      const uint8_t* bytes = a.data<uint8_t>();
      payload->buffers.emplace_back(bytes, bytes + a.nbytes());
      payload->names.push_back("layers." + std::to_string(i / 2) +
                               (i % 2 == 0 ? ".keys" : ".values"));
      omlx_tensor_view view{};
      view.struct_size = sizeof(omlx_tensor_view);
      view.dtype = dtype_code(a.dtype());
      view.ndim = static_cast<uint32_t>(a.ndim());
      for (size_t d = 0; d < a.ndim(); ++d) {
        view.shape[d] = static_cast<uint64_t>(a.shape(static_cast<int>(d)));
      }
      view.data = payload->buffers.back().data();
      view.nbytes = a.nbytes();
      view.name = payload->names.back().c_str();
      payload->views.push_back(view);
    }
    *out = payload.release();
  });
}

omlx_status omlx_payload_views(const omlx_payload* payload, const omlx_tensor_view** views,
                               size_t* n_views) {
  return omlx::guard([&] {
    require(payload != nullptr && views != nullptr && n_views != nullptr, "argument is null");
    *views = payload->views.data();
    *n_views = payload->views.size();
  });
}

void omlx_payload_release(omlx_payload* payload) { delete payload; }

omlx_status omlx_cache_restore(omlx_seq* seq, const omlx_cache_block* blocks, size_t n_blocks) {
  return omlx::guard([&] {
    require_detached(seq);
    require(cache_tokens(seq) == 0, "sequence cache is not empty");
    require(blocks != nullptr && n_blocks > 0, "restore needs at least one block");

    const omlx::LlamaModel& model = seq->engine->model;
    const omlx::LlamaConfig& c = model.config();
    const mx::Dtype dtype = model.dtype();
    const size_t n_tensors = 2 * static_cast<size_t>(c.num_hidden_layers);
    auto corrupt = [](const std::string& what) {
      throw Error(OMLX_E_CACHE_CORRUPT, "cache block " + what);
    };

    std::vector<std::vector<mx::array>> pieces(n_tensors);
    uint64_t total = 0;
    for (size_t b = 0; b < n_blocks; ++b) {
      require_struct(&blocks[b], "omlx_cache_block");
      const omlx_cache_block& block = blocks[b];
      if (block.n_views != n_tensors || block.views == nullptr) {
        corrupt("does not hold two tensors per layer");
      }
      uint64_t tokens = 0;
      for (size_t t = 0; t < n_tensors; ++t) {
        const omlx_tensor_view& v = block.views[t];
        require_struct(&v, "omlx_tensor_view");
        if (t == 0) tokens = v.shape[2];
        if (v.dtype != dtype_code(dtype)) corrupt("has the wrong dtype");
        if (v.ndim != 4 || v.shape[0] != 1 ||
            v.shape[1] != static_cast<uint64_t>(c.num_key_value_heads) ||
            v.shape[3] != static_cast<uint64_t>(c.head_dim)) {
          corrupt("has the wrong shape");
        }
        if (v.shape[2] == 0 || v.shape[2] != tokens) corrupt("has uneven token counts");
        if (v.shape[2] > static_cast<uint64_t>(INT32_MAX) - total) {
          throw Error(OMLX_E_OVERFLOW, "restored cache is too long");
        }
        const uint64_t expected = v.shape[1] * v.shape[2] * v.shape[3] * dtype.size();
        if (v.data == nullptr || v.nbytes != expected) corrupt("has the wrong byte size");

        std::unique_ptr<void, void (*)(void*)> copy(std::malloc(v.nbytes), &std::free);
        if (!copy) throw std::bad_alloc();
        std::memcpy(copy.get(), v.data, v.nbytes);
        pieces[t].push_back(mx::array(
            copy.get(),
            {1, c.num_key_value_heads, static_cast<int>(v.shape[2]), c.head_dim},
            dtype, [](void* p) { std::free(p); }));
        (void)copy.release();
      }
      total += tokens;
    }

    std::vector<omlx::KVCache> cache(static_cast<size_t>(c.num_hidden_layers));
    std::vector<mx::array> state;
    for (size_t l = 0; l < cache.size(); ++l) {
      cache[l].keys = mx::concatenate(pieces[2 * l], 2);
      cache[l].values = mx::concatenate(pieces[2 * l + 1], 2);
      cache[l].offset = static_cast<int>(total);
      state.push_back(*cache[l].keys);
      state.push_back(*cache[l].values);
    }
    mx::eval(state);
    seq->state.cache = std::move(cache);
  });
}

}  // extern "C"
