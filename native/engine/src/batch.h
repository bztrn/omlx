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
 */
class DecodeBatch {
 public:
  explicit DecodeBatch(const LlamaModel& model) : model_(model) {}

  size_t size() const { return rows_.size(); }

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

  mx::array sample(const std::vector<Row>& rows, const mx::array& logprobs) const;
  void detach(int row);
  void keep_rows(const std::vector<int>& keep);

  const LlamaModel& model_;
  std::vector<Row> rows_;
  std::vector<BatchKVCache> cache_;
  std::optional<mx::array> next_tokens_;
  std::vector<mx::array> next_logprobs_;
  std::vector<mx::array> current_logprobs_;
};

}  // namespace omlx
