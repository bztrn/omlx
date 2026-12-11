// SPDX-License-Identifier: Apache-2.0
#include "batch.h"

#include <algorithm>
#include <utility>

#include "omlx_engine.h"

namespace omlx {

namespace {

std::vector<LayerCache*> layer_pointers(std::vector<BatchKVCache>& caches) {
  std::vector<LayerCache*> out;
  for (BatchKVCache& c : caches) out.push_back(&c);
  return out;
}

std::vector<mx::array> split_rows(const mx::array& a) {
  std::vector<mx::array> out;
  for (int r = 0; r < a.shape(0); ++r) out.push_back(mx::take(a, r, 0));
  return out;
}

std::vector<KVCache> extract_row(const std::vector<BatchKVCache>& caches, int row) {
  std::vector<KVCache> out;
  for (const BatchKVCache& c : caches) out.push_back(c.extract(row));
  return out;
}

void append_state(const std::vector<KVCache>& caches, std::vector<mx::array>& out) {
  for (const KVCache& c : caches) {
    if (!c.keys) continue;
    out.push_back(*c.keys);
    out.push_back(*c.values);
  }
}

}  // namespace

void prefill(const LlamaModel& model, std::vector<KVCache>& cache, const mx::array& tokens) {
  std::vector<KVCache> next = cache;
  if (next.empty()) next.resize(static_cast<size_t>(model.config().num_hidden_layers));
  std::vector<LayerCache*> layers;
  for (KVCache& c : next) layers.push_back(&c);
  model.forward(tokens, layers);
  std::vector<mx::array> state;
  append_state(next, state);
  mx::eval(state);
  cache = std::move(next);
}

mx::array DecodeBatch::sample(const std::vector<Row>& rows, const mx::array& logprobs,
                              std::vector<std::optional<mx::array>>& keys) const {
  keys.assign(rows.size(), std::nullopt);
  bool all_greedy = std::all_of(rows.begin(), rows.end(),
                                [](const Row& r) { return r.seq->temperature == 0.0f; });
  if (all_greedy) return mx::argmax(logprobs, -1);

  std::vector<mx::array> picks;
  for (size_t r = 0; r < rows.size(); ++r) {
    const SeqState& seq = *rows[r].seq;
    int row = static_cast<int>(r);
    auto lp = mx::slice(logprobs, {row, 0}, {row + 1, logprobs.shape(1)});
    if (seq.temperature == 0.0f) {
      picks.push_back(mx::argmax(lp, -1));
      continue;
    }
    auto [next_key, sub_key] = mx::random::split(*seq.key);
    keys[r] = next_key;
    auto scaled = mx::multiply(lp, mx::array(1.0f / seq.temperature));
    picks.push_back(mx::random::categorical(scaled, -1, sub_key));
  }
  return mx::concatenate(picks, 0);
}

void DecodeBatch::insert(uint64_t uid, SeqState* seq, uint32_t last_token) {
  std::vector<BatchKVCache> sub;
  for (const KVCache& c : seq->cache) sub.push_back(BatchKVCache::from_single(c));

  std::vector<Row> rows = {Row{uid, seq}};
  int32_t token = static_cast<int32_t>(last_token);
  auto inputs = mx::array(&token, {1, 1}, mx::int32);
  auto logits = model_.forward(inputs, layer_pointers(sub));
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  std::vector<std::optional<mx::array>> keys;
  auto sampled = sample(rows, logprobs, keys);

  State next = state_;
  if (next.rows.empty()) {
    next.cache = std::move(sub);
    next.next_tokens = sampled;
  } else {
    for (size_t l = 0; l < next.cache.size(); ++l) next.cache[l].extend(sub[l]);
    next.next_tokens = mx::concatenate({*next.next_tokens, sampled}, 0);
  }
  // Event logprobs are float32 for the ABI; sampling stays in the model dtype.
  next.next_logprobs.push_back(mx::take(mx::astype(logprobs, mx::float32), 0, 0));
  next.rows.push_back(rows[0]);

  std::vector<mx::array> pending = {sampled, logprobs};
  if (keys[0]) pending.push_back(*keys[0]);
  mx::async_eval(pending);

  state_ = std::move(next);
  seq->cache.clear();
  if (keys[0]) seq->key = keys[0];
}

void DecodeBatch::step(std::vector<StepEvent>& events) {
  events.clear();
  if (state_.rows.empty()) return;

  State next = state_;
  auto current_tokens = *state_.next_tokens;
  auto logits = model_.forward(mx::expand_dims(current_tokens, 1), layer_pointers(next.cache));
  // MLX writes the new token into the cache buffer in place only if nothing else holds
  // the old buffer. The new buffers hold the same tokens before idx, so the batch adopts
  // them while keeping its token counts until the commit.
  for (size_t l = 0; l < next.cache.size(); ++l) {
    state_.cache[l].keys = next.cache[l].keys;
    state_.cache[l].values = next.cache[l].values;
  }
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  std::vector<std::optional<mx::array>> keys;
  next.next_tokens = sample(next.rows, logprobs, keys);
  next.next_logprobs = split_rows(mx::astype(logprobs, mx::float32));

  std::vector<mx::array> pending = {*next.next_tokens};
  pending.insert(pending.end(), next.next_logprobs.begin(), next.next_logprobs.end());
  for (const std::optional<mx::array>& key : keys) {
    if (key) pending.push_back(*key);
  }
  mx::async_eval(pending);

  std::vector<mx::array> ready = {current_tokens};
  ready.insert(ready.end(), state_.next_logprobs.begin(), state_.next_logprobs.end());
  mx::eval(ready);

  auto tokens = mx::astype(current_tokens, mx::uint32);
  mx::eval(tokens);
  const uint32_t* host = tokens.data<uint32_t>();

  std::vector<StepEvent> out;
  std::vector<int> keep;
  std::vector<std::pair<SeqState*, std::vector<KVCache>>> detached;
  std::vector<mx::array> detached_state;
  for (size_t r = 0; r < next.rows.size(); ++r) {
    const SeqState& seq = *next.rows[r].seq;
    uint32_t token = host[r];
    uint32_t finish = OMLX_FINISH_NONE;
    if (seq.generated + 1 >= seq.max_tokens) finish = OMLX_FINISH_LENGTH;
    if (std::find(seq.stop_tokens.begin(), seq.stop_tokens.end(), token) !=
        seq.stop_tokens.end()) {
      finish = OMLX_FINISH_STOP;
    }
    out.push_back(StepEvent{next.rows[r].uid, token, finish,
                            static_cast<uint32_t>(next.cache.front().offset[r]),
                            state_.next_logprobs[r].data<float>()});
    if (finish == OMLX_FINISH_NONE) {
      keep.push_back(static_cast<int>(r));
    } else {
      detached.emplace_back(next.rows[r].seq, extract_row(next.cache, static_cast<int>(r)));
      append_state(detached.back().second, detached_state);
    }
  }
  if (!detached_state.empty()) mx::eval(detached_state);
  if (keep.size() < next.rows.size()) keep_rows(next, keep);

  // Commit: nothing below evaluates or allocates MLX memory.
  for (size_t r = 0; r < state_.rows.size(); ++r) {
    SeqState& seq = *state_.rows[r].seq;
    seq.generated += 1;
    if (keys[r]) seq.key = keys[r];
  }
  for (auto& [seq, cache] : detached) seq->cache = std::move(cache);
  current_logprobs_ = std::move(state_.next_logprobs);
  state_ = std::move(next);
  events = std::move(out);
}

void DecodeBatch::remove(uint64_t uid) {
  auto it = std::find_if(state_.rows.begin(), state_.rows.end(),
                         [uid](const Row& r) { return r.uid == uid; });
  int row = static_cast<int>(it - state_.rows.begin());
  std::vector<KVCache> cache = extract_row(state_.cache, row);
  std::vector<mx::array> cache_state;
  append_state(cache, cache_state);
  mx::eval(cache_state);

  State next = state_;
  std::vector<int> keep;
  for (int r = 0; r < static_cast<int>(next.rows.size()); ++r) {
    if (r != row) keep.push_back(r);
  }
  keep_rows(next, keep);

  it->seq->cache = std::move(cache);
  state_ = std::move(next);
}

void DecodeBatch::keep_rows(State& state, const std::vector<int>& keep) {
  if (keep.empty()) {
    state = State{};
    return;
  }
  std::vector<Row> rows;
  std::vector<mx::array> logprobs;
  for (int r : keep) {
    rows.push_back(state.rows[r]);
    logprobs.push_back(state.next_logprobs[r]);
  }
  state.rows = std::move(rows);
  state.next_logprobs = std::move(logprobs);
  for (BatchKVCache& c : state.cache) c.filter(keep);
  state.next_tokens = mx::take(
      *state.next_tokens, mx::array(keep.data(), {static_cast<int>(keep.size())}, mx::int32), 0);
}

}  // namespace omlx
