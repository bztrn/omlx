// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <cstdint>
#include <optional>
#include <vector>

#include "kv_cache.h"
#include "llama.h"

namespace omlx {

/** Per-sequence state that travels with a row through the decode batch. */
struct SeqState {
  uint32_t max_tokens = 0;
  float temperature = 0.0f;
  std::vector<uint32_t> stop_tokens;
  std::optional<mx::array> key;
  std::vector<KVCache> cache;
  uint32_t generated = 0;
};

/**
 * Runs tokens of shape [1, n] through the model and appends them to cache.
 * If it throws, cache is left as it was.
 */
void prefill(const LlamaModel& model, std::vector<KVCache>& cache, const mx::array& tokens);

struct StepEvent {
  uint64_t uid;
  uint32_t token;
  uint32_t finish;
  uint32_t cache_tokens;
  const float* logprobs;
};

/**
 * The rows that are decoding. Mirrors mlx-lm's GenerationBatch: every row has
 * one sampled token that the next step returns and feeds to the model.
 * insert, step and remove are transactional: if one throws, the batch and
 * every sequence are left as they were before the call.
 */
class DecodeBatch {
 public:
  explicit DecodeBatch(const LlamaModel& model) : model_(model) {}

  size_t size() const { return state_.rows.size(); }

  /** Takes the cache out of seq, feeds last_token and samples the first token. */
  void insert(uint64_t uid, SeqState* seq, uint32_t last_token);
  /** One step for all rows. Finished rows leave the batch with their cache restored. */
  void step(std::vector<StepEvent>& events);
  /** Takes the row out; its cache goes back to its sequence. uid must be in the batch. */
  void remove(uint64_t uid);

 private:
  struct Row {
    uint64_t uid;
    SeqState* seq;
  };

  /** The batch state that one call replaces as a whole once its evaluation succeeds. */
  struct State {
    std::vector<Row> rows;
    std::vector<BatchKVCache> cache;
    std::optional<mx::array> next_tokens;
    std::vector<mx::array> next_logprobs;
  };

  /** Samples one token per row; keys receives each row's advanced key, if it has one. */
  mx::array sample(const std::vector<Row>& rows, const mx::array& logprobs,
                   std::vector<std::optional<mx::array>>& keys) const;
  static void keep_rows(State& state, const std::vector<int>& keep);

  const LlamaModel& model_;
  State state_;
  std::vector<mx::array> current_logprobs_;
};

}  // namespace omlx
