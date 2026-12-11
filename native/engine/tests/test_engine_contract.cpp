// SPDX-License-Identifier: Apache-2.0
#include <cmath>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <thread>
#include <unordered_map>

#include "mlx/mlx.h"

#include "check.h"
#include "omlx_engine.h"

#define CHECK_STATUS(call, want)                                                  \
  do {                                                                            \
    omlx_status status_ = (call);                                                 \
    if (status_ != (want)) {                                                      \
      std::fprintf(stderr, "%s:%d: %s returned %d (%s), want %s\n", __FILE__, __LINE__, \
                   #call, status_, omlx_last_error(), #want);                     \
      std::exit(1);                                                               \
    }                                                                             \
  } while (0)

static omlx_engine* load_engine() {
  std::string dir = golden_path("model");
  omlx_load_params params{sizeof(omlx_load_params), 0, dir.c_str()};
  omlx_engine* engine = nullptr;
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_OK);
  return engine;
}

static omlx_seq* new_seq(omlx_engine* engine, uint32_t max_tokens) {
  omlx_seq_params params{sizeof(omlx_seq_params), max_tokens, 0.0f, 0, 0, nullptr, 0};
  omlx_seq* seq = nullptr;
  CHECK_STATUS(omlx_seq_new(engine, &params, &seq), OMLX_OK);
  return seq;
}

static void runtime_calls_work_without_an_engine() {
  CHECK(omlx_abi_version() == 0);
  omlx_rt_config config{sizeof(omlx_rt_config), 0, 0, 0};
  CHECK_STATUS(omlx_rt_init(&config), OMLX_OK);
  CHECK(std::strcmp(omlx_last_error(), "") == 0);
  config.struct_size = 4;
  CHECK_STATUS(omlx_rt_init(&config), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "omlx_rt_config has a struct_size that is too small") == 0);
  CHECK_STATUS(omlx_rt_init(nullptr), OMLX_E_INVALID);

  omlx_memory_stats stats{sizeof(omlx_memory_stats), 0, 0, 0, 0};
  omlx_engine* engine = load_engine();
  CHECK_STATUS(omlx_rt_memory(&stats), OMLX_OK);
  CHECK(stats.active_bytes >= 82560);
  CHECK(stats.peak_bytes >= stats.active_bytes);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void load_reports_bad_model_directories() {
  omlx_engine* engine = nullptr;
  std::string missing = golden_path("does-not-exist");
  omlx_load_params params{sizeof(omlx_load_params), 0, missing.c_str()};
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_E_INVALID);
  CHECK(engine == nullptr);
  CHECK(std::string(omlx_last_error()).find("config.json") != std::string::npos);

  namespace fs = std::filesystem;
  fs::path dir = fs::temp_directory_path() / "omlx-engine-contract-unsupported";
  fs::create_directories(dir);
  std::ofstream(dir / "config.json") << "{\"model_type\": \"qwen3\"}";
  std::string unsupported = dir.string();
  params.model_dir = unsupported.c_str();
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_UNSUPPORTED);
  CHECK(std::strcmp(omlx_last_error(), "model_type qwen3 is not supported") == 0);
  fs::remove_all(dir);

  params.model_dir = nullptr;
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_E_INVALID);
}

static void describe_reports_the_model_geometry() {
  omlx_engine* engine = load_engine();
  omlx_engine_info info{};
  info.struct_size = sizeof(omlx_engine_info);
  CHECK_STATUS(omlx_engine_describe(engine, &info), OMLX_OK);
  CHECK(info.vocab_size == 64);
  CHECK(info.num_layers == 2);
  CHECK(info.hidden_size == 32);
  CHECK(info.num_kv_heads == 2);
  CHECK(info.head_dim == 8);
  CHECK(info.kv_dtype == OMLX_DTYPE_FLOAT32);
  CHECK(info.kv_bytes_per_token == 256);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void foreign_thread_calls_are_refused() {
  omlx_engine* engine = load_engine();
  omlx_seq* seq = new_seq(engine, 4);
  omlx_status statuses[7] = {};
  std::string message;
  std::thread other([&] {
    omlx_engine_info info{};
    info.struct_size = sizeof(omlx_engine_info);
    statuses[0] = omlx_engine_describe(engine, &info);
    omlx_seq_params params{sizeof(omlx_seq_params), 4, 0.0f, 0, 0, nullptr, 0};
    omlx_seq* created = nullptr;
    statuses[1] = omlx_seq_new(engine, &params, &created);
    uint32_t token = 1;
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    statuses[2] = omlx_prefill(seq, &token, 1, &result);
    uint64_t uid = 0;
    statuses[3] = omlx_batch_insert(engine, seq, 1, &uid);
    omlx_token_event event{};
    size_t n = 0;
    statuses[4] = omlx_decode_step(engine, &event, 1, &n);
    message = omlx_last_error();
    statuses[5] = omlx_seq_free(seq);
    statuses[6] = omlx_engine_free(engine);
  });
  other.join();
  for (omlx_status status : statuses) CHECK(status == OMLX_E_WRONG_THREAD);
  CHECK(message == "called from a thread that is not the engine thread");

  uint64_t uid = 0;
  CHECK_STATUS(omlx_batch_insert(engine, seq, 1, &uid), OMLX_OK);
  omlx_seq* detached = nullptr;
  CHECK_STATUS(omlx_batch_remove(engine, uid, &detached), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(seq), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void misuse_is_reported_and_leaves_state_intact() {
  omlx_engine* engine = load_engine();
  omlx_seq* created = nullptr;
  omlx_seq_params zero{sizeof(omlx_seq_params), 0, 0.0f, 0, 0, nullptr, 0};
  CHECK_STATUS(omlx_seq_new(engine, &zero, &created), OMLX_E_INVALID);
  omlx_seq_params cold{sizeof(omlx_seq_params), 4, -1.0f, 0, 0, nullptr, 0};
  CHECK_STATUS(omlx_seq_new(engine, &cold, &created), OMLX_E_INVALID);

  omlx_seq* a = new_seq(engine, 3);
  omlx_seq* b = new_seq(engine, 3);
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  uint32_t out_of_range[2] = {5, 64};
  CHECK_STATUS(omlx_prefill(a, out_of_range, 2, &result), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "token is out of range") == 0);
  CHECK_STATUS(omlx_prefill(a, out_of_range, 0, &result), OMLX_E_INVALID);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(a, 0, OMLX_CACHE_END, &payload), OMLX_E_INVALID);

  uint64_t uid_a = 0;
  uint64_t uid_b = 0;
  CHECK_STATUS(omlx_batch_insert(engine, a, 64, &uid_a), OMLX_E_INVALID);
  CHECK_STATUS(omlx_batch_insert(engine, a, 5, &uid_a), OMLX_OK);
  CHECK_STATUS(omlx_batch_insert(engine, b, 6, &uid_b), OMLX_OK);
  CHECK(uid_a == 0 && uid_b == 1);
  CHECK_STATUS(omlx_batch_insert(engine, a, 5, &uid_a), OMLX_E_INVALID);
  CHECK_STATUS(omlx_prefill(a, out_of_range, 1, &result), OMLX_E_INVALID);
  CHECK_STATUS(omlx_seq_free(a), OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "sequence is in the decode batch") == 0);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_E_INVALID);

  omlx_token_event events[2] = {};
  size_t n = 0;
  CHECK_STATUS(omlx_decode_step(engine, events, 1, &n), OMLX_E_OVERFLOW);
  CHECK(n == 2);
  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK(n == 2);
  CHECK(events[0].uid == 0 && events[1].uid == 1);
  CHECK(events[0].cache_tokens == 2 && events[1].cache_tokens == 2);
  CHECK(events[0].finish == OMLX_FINISH_NONE);

  omlx_seq* detached = nullptr;
  CHECK_STATUS(omlx_batch_remove(engine, 7, &detached), OMLX_E_INVALID);
  CHECK_STATUS(omlx_batch_remove(engine, uid_a, &detached), OMLX_OK);
  CHECK(detached == a);
  CHECK_STATUS(omlx_batch_remove(engine, uid_a, &detached), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 1, 1, &payload), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 0, 3, &payload), OMLX_E_INVALID);
  CHECK_STATUS(omlx_cache_extract(a, 0, OMLX_CACHE_END, &payload), OMLX_OK);
  const omlx_tensor_view* views = nullptr;
  CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);
  CHECK(n == 4 && views[0].shape[2] == 2);
  omlx_payload_release(payload);

  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK_STATUS(omlx_decode_step(engine, events, 2, &n), OMLX_OK);
  CHECK(n == 1 && events[0].uid == uid_b && events[0].finish == OMLX_FINISH_LENGTH);
  CHECK_STATUS(omlx_decode_step(engine, nullptr, 0, &n), OMLX_OK);
  CHECK(n == 0);
  CHECK_STATUS(omlx_batch_remove(engine, uid_b, &detached), OMLX_E_INVALID);

  CHECK_STATUS(omlx_seq_free(a), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(b), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void corrupt_blocks_are_rejected() {
  omlx_engine* engine = load_engine();
  omlx_seq* source = new_seq(engine, 4);
  uint32_t prompt[3] = {1, 2, 3};
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  CHECK_STATUS(omlx_prefill(source, prompt, 3, &result), OMLX_OK);
  CHECK(result.cache_tokens == 3);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(source, 0, 3, &payload), OMLX_OK);
  const omlx_tensor_view* views = nullptr;
  size_t n = 0;
  CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);

  omlx_seq* target = new_seq(engine, 4);
  auto restore_with = [&](auto&& damage) {
    std::vector<omlx_tensor_view> copy(views, views + n);
    damage(copy);
    omlx_cache_block block{sizeof(omlx_cache_block), 0, copy.data(), copy.size()};
    return omlx_cache_restore(target, &block, 1);
  };
  CHECK(restore_with([](auto& v) { v[1].dtype = OMLX_DTYPE_FLOAT16; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(std::strcmp(omlx_last_error(), "cache block has the wrong dtype") == 0);
  CHECK(restore_with([](auto& v) { v[0].shape[1] = 4; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[2].shape[2] = 2; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[3].nbytes -= 4; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v[3].data = nullptr; }) == OMLX_E_CACHE_CORRUPT);
  CHECK(restore_with([](auto& v) { v.pop_back(); }) == OMLX_E_CACHE_CORRUPT);
  CHECK_STATUS(omlx_cache_restore(target, nullptr, 0), OMLX_E_INVALID);

  CHECK(restore_with([](auto&) {}) == OMLX_OK);
  CHECK(restore_with([](auto&) {}) == OMLX_E_INVALID);
  CHECK(std::strcmp(omlx_last_error(), "sequence cache is not empty") == 0);
  omlx_payload* again = nullptr;
  CHECK_STATUS(omlx_cache_extract(target, 0, OMLX_CACHE_END, &again), OMLX_OK);
  const omlx_tensor_view* restored = nullptr;
  size_t m = 0;
  CHECK_STATUS(omlx_payload_views(again, &restored, &m), OMLX_OK);
  CHECK(m == n);
  for (size_t i = 0; i < n; ++i) {
    CHECK(restored[i].nbytes == views[i].nbytes);
    CHECK(std::memcmp(restored[i].data, views[i].data, views[i].nbytes) == 0);
  }
  omlx_payload_release(again);
  omlx_payload_release(payload);
  CHECK_STATUS(omlx_seq_free(source), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(target), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
}

static void payloads_outlive_the_engine_on_another_thread() {
  omlx_engine* engine = load_engine();
  omlx_seq* seq = new_seq(engine, 4);
  uint32_t prompt[2] = {9, 8};
  omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
  CHECK_STATUS(omlx_prefill(seq, prompt, 2, &result), OMLX_OK);
  omlx_payload* payload = nullptr;
  CHECK_STATUS(omlx_cache_extract(seq, 0, OMLX_CACHE_END, &payload), OMLX_OK);
  CHECK_STATUS(omlx_seq_free(seq), OMLX_OK);
  CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);

  size_t bytes = 0;
  std::thread reader([&] {
    const omlx_tensor_view* views = nullptr;
    size_t n = 0;
    if (omlx_payload_views(payload, &views, &n) == OMLX_OK) {
      for (size_t i = 0; i < n; ++i) bytes += views[i].nbytes;
    }
    omlx_payload_release(payload);
  });
  reader.join();
  CHECK(bytes == 4u * 2u * 2u * 8u * 4u);
}

static void half_precision_models_keep_their_cache_dtype() {
  namespace fs = std::filesystem;
  namespace mx = mlx::core;
  struct Case {
    mx::Dtype dtype;
    uint32_t code;
    const char* dir;
  };
  for (const Case& c : {Case{mx::float16, OMLX_DTYPE_FLOAT16, "omlx-engine-contract-f16"},
                        Case{mx::bfloat16, OMLX_DTYPE_BFLOAT16, "omlx-engine-contract-bf16"}}) {
    fs::path dir = fs::temp_directory_path() / c.dir;
    fs::remove_all(dir);
    fs::create_directories(dir);
    fs::copy_file(golden_path("model/config.json"), dir / "config.json");
    std::unordered_map<std::string, mx::array> weights;
    for (auto& [name, value] : mx::load_safetensors(golden_path("model/model.safetensors")).first) {
      weights.insert_or_assign(name, mx::astype(value, c.dtype));
    }
    mx::save_safetensors((dir / "model.safetensors").string(), weights);

    std::string path = dir.string();
    omlx_load_params params{sizeof(omlx_load_params), 0, path.c_str()};
    omlx_engine* engine = nullptr;
    CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_OK);
    omlx_engine_info info{};
    info.struct_size = sizeof(omlx_engine_info);
    CHECK_STATUS(omlx_engine_describe(engine, &info), OMLX_OK);
    CHECK(info.kv_dtype == c.code);
    CHECK(info.kv_bytes_per_token == 128);

    omlx_seq* source = new_seq(engine, 4);
    uint32_t prompt[3] = {1, 2, 3};
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    CHECK_STATUS(omlx_prefill(source, prompt, 3, &result), OMLX_OK);
    omlx_payload* payload = nullptr;
    CHECK_STATUS(omlx_cache_extract(source, 0, OMLX_CACHE_END, &payload), OMLX_OK);
    const omlx_tensor_view* views = nullptr;
    size_t n = 0;
    CHECK_STATUS(omlx_payload_views(payload, &views, &n), OMLX_OK);
    CHECK(n == 4);
    for (size_t i = 0; i < n; ++i) {
      CHECK(views[i].dtype == c.code);
      CHECK(views[i].nbytes == 2u * 3u * 8u * 2u);
    }

    omlx_seq* target = new_seq(engine, 4);
    std::vector<omlx_tensor_view> relabeled(views, views + n);
    relabeled[0].dtype = OMLX_DTYPE_FLOAT32;
    omlx_cache_block block{sizeof(omlx_cache_block), 0, relabeled.data(), relabeled.size()};
    CHECK_STATUS(omlx_cache_restore(target, &block, 1), OMLX_E_CACHE_CORRUPT);
    block.views = views;
    CHECK_STATUS(omlx_cache_restore(target, &block, 1), OMLX_OK);
    uint64_t uid = 0;
    CHECK_STATUS(omlx_batch_insert(engine, target, 4, &uid), OMLX_OK);
    // The event logprobs are float32 whatever the model dtype: vocab_size
    // finite values, peaking at the reported (greedy) token, summing to 1.
    for (uint32_t step = 0; step < 3; ++step) {
      omlx_token_event event{};
      event.struct_size = sizeof(omlx_token_event);
      CHECK_STATUS(omlx_decode_step(engine, &event, 1, &n), OMLX_OK);
      CHECK(n == 1 && event.cache_tokens == 5 + step && event.token < info.vocab_size);
      CHECK(event.logprobs != nullptr);
      uint32_t best = 0;
      double total = 0.0;
      for (uint32_t v = 0; v < info.vocab_size; ++v) {
        CHECK(std::isfinite(event.logprobs[v]));
        if (event.logprobs[v] > event.logprobs[best]) best = v;
        total += std::exp(static_cast<double>(event.logprobs[v]));
      }
      CHECK(best == event.token);
      CHECK(std::fabs(std::log(total)) < 1e-2);
    }

    omlx_payload_release(payload);
    omlx_seq* detached = nullptr;
    CHECK_STATUS(omlx_batch_remove(engine, uid, &detached), OMLX_OK);
    CHECK_STATUS(omlx_seq_free(source), OMLX_OK);
    CHECK_STATUS(omlx_seq_free(target), OMLX_OK);
    CHECK_STATUS(omlx_engine_free(engine), OMLX_OK);
    fs::remove_all(dir);
  }
}

static void mixed_dtype_models_are_refused() {
  namespace fs = std::filesystem;
  namespace mx = mlx::core;
  fs::path dir = fs::temp_directory_path() / "omlx-engine-contract-mixed";
  fs::remove_all(dir);
  fs::create_directories(dir);
  fs::copy_file(golden_path("model/config.json"), dir / "config.json");
  std::unordered_map<std::string, mx::array> weights;
  for (auto& [name, value] : mx::load_safetensors(golden_path("model/model.safetensors")).first) {
    bool norm = name.ends_with("norm.weight");
    weights.insert_or_assign(name, norm ? value : mx::astype(value, mx::bfloat16));
  }
  mx::save_safetensors((dir / "model.safetensors").string(), weights);

  std::string path = dir.string();
  omlx_load_params params{sizeof(omlx_load_params), 0, path.c_str()};
  omlx_engine* engine = nullptr;
  CHECK_STATUS(omlx_engine_load(&params, &engine), OMLX_UNSUPPORTED);
  CHECK(engine == nullptr);
  CHECK(std::strcmp(omlx_last_error(),
                    "weight model.layers.0.input_layernorm.weight is float32 but the embedding "
                    "is bfloat16") == 0);
  fs::remove_all(dir);
}

int main() {
  runtime_calls_work_without_an_engine();
  load_reports_bad_model_directories();
  describe_reports_the_model_geometry();
  foreign_thread_calls_are_refused();
  misuse_is_reported_and_leaves_state_intact();
  corrupt_blocks_are_rejected();
  payloads_outlive_the_engine_on_another_thread();
  half_precision_models_keep_their_cache_dtype();
  mixed_dtype_models_are_refused();
  std::puts("test_engine_contract ok");
  return 0;
}
