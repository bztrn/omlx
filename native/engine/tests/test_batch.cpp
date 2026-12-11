// SPDX-License-Identifier: Apache-2.0
#include <cstring>
#include <stdexcept>
#include <vector>

#include "batch.h"
#include "check.h"
#include "omlx_engine.h"

namespace mx = mlx::core;
using omlx::DecodeBatch;
using omlx::KVCache;
using omlx::LlamaModel;
using omlx::SeqState;
using omlx::StepEvent;

struct Event {
  uint64_t uid;
  uint32_t token;
  uint32_t finish;
  uint32_t cache_tokens;
  std::vector<float> logprobs;

  bool operator==(const Event&) const = default;
};

static SeqState sampled_seq(const LlamaModel& model, uint32_t max_tokens, uint64_t seed) {
  SeqState seq;
  seq.max_tokens = max_tokens;
  seq.temperature = 0.7f;
  seq.key = mx::random::key(seed);
  seq.cache.resize(static_cast<size_t>(model.config().num_hidden_layers));
  return seq;
}

static std::vector<Event> step(DecodeBatch& batch, const LlamaModel& model) {
  std::vector<StepEvent> raw;
  batch.step(raw);
  const size_t vocab = static_cast<size_t>(model.config().vocab_size);
  std::vector<Event> out;
  for (const StepEvent& e : raw) {
    out.push_back(Event{e.uid, e.token, e.finish, e.cache_tokens,
                        std::vector<float>(e.logprobs, e.logprobs + vocab)});
  }
  return out;
}

static bool same_array(const std::optional<mx::array>& a, const std::optional<mx::array>& b) {
  return a && b && a->shape() == b->shape() && mx::array_equal(*a, *b).item<bool>();
}

/** A cache whose second layer has one key-value head too many: the forward pass throws. */
static std::vector<KVCache> malformed_cache(const LlamaModel& model) {
  const int heads = model.config().num_key_value_heads;
  const int dim = model.config().head_dim;
  std::vector<KVCache> cache(2);
  cache[0].keys = mx::zeros({1, heads, 3, dim});
  cache[0].values = mx::zeros({1, heads, 3, dim});
  cache[1].keys = mx::zeros({1, heads + 1, 3, dim});
  cache[1].values = mx::zeros({1, heads + 1, 3, dim});
  cache[0].offset = 3;
  cache[1].offset = 3;
  return cache;
}

static void failed_insert_leaves_batch_and_sequence_unchanged() {
  LlamaModel model = LlamaModel::load(golden_path("model"));
  SeqState ref_a = sampled_seq(model, 4, 11);
  DecodeBatch reference(model);
  reference.insert(0, &ref_a, 5);
  std::vector<std::vector<Event>> expected;
  for (int i = 0; i < 4; ++i) expected.push_back(step(reference, model));

  SeqState a = sampled_seq(model, 4, 11);
  DecodeBatch batch(model);
  batch.insert(0, &a, 5);
  CHECK(step(batch, model) == expected[0]);

  SeqState bad = sampled_seq(model, 4, 12);
  bad.cache = malformed_cache(model);
  std::optional<mx::array> key_before = bad.key;
  bool threw = false;
  try {
    batch.insert(1, &bad, 7);
  } catch (const std::invalid_argument&) {
    threw = true;
  }
  CHECK(threw);
  CHECK(batch.size() == 1);
  CHECK(bad.cache.size() == 2);
  CHECK(bad.cache[0].offset == 3 && bad.cache[1].offset == 3);
  CHECK(bad.cache[1].keys->shape() == mx::Shape({1, 3, 3, 8}));
  CHECK(same_array(bad.key, key_before));

  for (int i = 1; i < 4; ++i) CHECK(step(batch, model) == expected[i]);
  CHECK(batch.size() == 0);
  CHECK(a.generated == 4);
  CHECK(a.cache.size() == 2 && a.cache[0].offset == 5 && a.cache[1].offset == 5);
}

static void failed_step_leaves_batch_and_sequences_unchanged() {
  LlamaModel model = LlamaModel::load(golden_path("model"));
  SeqState ref_a = sampled_seq(model, 3, 21);
  SeqState ref_b = sampled_seq(model, 6, 22);
  DecodeBatch reference(model);
  reference.insert(0, &ref_a, 5);
  reference.insert(1, &ref_b, 9);
  std::vector<std::vector<Event>> expected;
  for (int i = 0; i < 5; ++i) expected.push_back(step(reference, model));
  CHECK(expected[2].size() == 2 && expected[2][0].finish == OMLX_FINISH_LENGTH);

  SeqState a = sampled_seq(model, 3, 21);
  SeqState b = sampled_seq(model, 6, 22);
  DecodeBatch batch(model);
  batch.insert(0, &a, 5);
  batch.insert(1, &b, 9);
  for (int i = 0; i < 2; ++i) CHECK(step(batch, model) == expected[i]);

  // A key of the wrong shape makes sampling throw after row 0 has drawn its token.
  std::optional<mx::array> key_a = a.key;
  std::optional<mx::array> key_b = b.key;
  b.key = mx::array({1.0f});
  bool threw = false;
  try {
    std::vector<StepEvent> events;
    batch.step(events);
  } catch (const std::invalid_argument&) {
    threw = true;
  }
  CHECK(threw);
  CHECK(batch.size() == 2);
  CHECK(a.generated == 2 && b.generated == 2);
  CHECK(a.cache.empty() && b.cache.empty());
  CHECK(same_array(a.key, key_a));

  b.key = key_b;
  for (int i = 2; i < 5; ++i) CHECK(step(batch, model) == expected[i]);
  CHECK(batch.size() == 1);
  CHECK(a.generated == 3);
  CHECK(a.cache.size() == 2 && a.cache[0].offset == 4 && a.cache[1].offset == 4);
}

static void failed_prefill_leaves_the_cache_unchanged() {
  LlamaModel model = LlamaModel::load(golden_path("model"));
  std::vector<KVCache> cache = malformed_cache(model);
  std::optional<mx::array> keys_before = cache[0].keys;
  uint32_t prompt[2] = {4, 6};
  bool threw = false;
  try {
    omlx::prefill(model, cache, mx::array(prompt, {1, 2}, mx::uint32));
  } catch (const std::invalid_argument&) {
    threw = true;
  }
  CHECK(threw);
  CHECK(cache.size() == 2);
  CHECK(cache[0].offset == 3 && cache[1].offset == 3);
  CHECK(cache[0].keys->shape() == mx::Shape({1, 2, 3, 8}));
  CHECK(same_array(cache[0].keys, keys_before));

  std::vector<KVCache> fresh;
  omlx::prefill(model, fresh, mx::array(prompt, {1, 2}, mx::uint32));
  CHECK(fresh.size() == 2);
  CHECK(fresh[0].offset == 2 && fresh[1].offset == 2);
}

int main() {
  failed_insert_leaves_batch_and_sequence_unchanged();
  failed_step_leaves_batch_and_sequences_unchanged();
  failed_prefill_leaves_the_cache_unchanged();
  std::puts("test_batch ok");
  return 0;
}
