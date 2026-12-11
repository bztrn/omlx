// SPDX-License-Identifier: Apache-2.0
#include "batch.h"

#include <algorithm>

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

}  // namespace

mx::array DecodeBatch::sample(const std::vector<Row>& rows, const mx::array& logprobs) const {
  bool all_greedy = std::all_of(rows.begin(), rows.end(),
                                [](const Row& r) { return r.seq->temperature == 0.0f; });
  if (all_greedy) return mx::argmax(logprobs, -1);

  std::vector<mx::array> picks;
  for (size_t r = 0; r < rows.size(); ++r) {
    SeqState& seq = *rows[r].seq;
    int row = static_cast<int>(r);
    auto lp = mx::slice(logprobs, {row, 0}, {row + 1, logprobs.shape(1)});
    if (seq.temperature == 0.0f) {
      picks.push_back(mx::argmax(lp, -1));
      continue;
    }
    auto [next_key, sub_key] = mx::random::split(*seq.key);
    seq.key = next_key;
    auto scaled = mx::multiply(lp, mx::array(1.0f / seq.temperature));
    picks.push_back(mx::random::categorical(scaled, -1, sub_key));
  }
  return mx::concatenate(picks, 0);
}

void DecodeBatch::insert(uint64_t uid, SeqState* seq, uint32_t last_token) {
  std::vector<BatchKVCache> sub;
  for (const KVCache& c : seq->cache) sub.push_back(BatchKVCache::from_single(c));
  seq->cache.clear();

  std::vector<Row> rows = {Row{uid, seq}};
  int32_t token = static_cast<int32_t>(last_token);
  auto inputs = mx::array(&token, {1, 1}, mx::int32);
  auto logits = model_.forward(inputs, layer_pointers(sub));
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  auto sampled = sample(rows, logprobs);

  std::vector<mx::array> pending = {sampled, logprobs};
  if (seq->key) pending.push_back(*seq->key);
  mx::async_eval(pending);

  if (rows_.empty()) {
    cache_ = std::move(sub);
    next_tokens_ = sampled;
  } else {
    for (size_t l = 0; l < cache_.size(); ++l) cache_[l].extend(sub[l]);
    next_tokens_ = mx::concatenate({*next_tokens_, sampled}, 0);
  }
  // Event logprobs are float32 for the ABI; sampling stays in the model dtype.
  next_logprobs_.push_back(mx::take(mx::astype(logprobs, mx::float32), 0, 0));
  rows_.push_back(rows[0]);
}

void DecodeBatch::step(std::vector<StepEvent>& events) {
  events.clear();
  if (rows_.empty()) return;

  auto current_tokens = *next_tokens_;
  current_logprobs_ = std::move(next_logprobs_);

  auto logits = model_.forward(mx::expand_dims(current_tokens, 1), layer_pointers(cache_));
  logits = mx::squeeze(logits, 1);
  auto logprobs = mx::subtract(logits, mx::logsumexp(logits, -1, true));
  next_tokens_ = sample(rows_, logprobs);
  next_logprobs_ = split_rows(mx::astype(logprobs, mx::float32));

  std::vector<mx::array> pending = {*next_tokens_};
  pending.insert(pending.end(), next_logprobs_.begin(), next_logprobs_.end());
  for (const Row& r : rows_) {
    if (r.seq->key) pending.push_back(*r.seq->key);
  }
  mx::async_eval(pending);

  std::vector<mx::array> ready = {current_tokens};
  ready.insert(ready.end(), current_logprobs_.begin(), current_logprobs_.end());
  mx::eval(ready);

  auto tokens = mx::astype(current_tokens, mx::uint32);
  mx::eval(tokens);
  const uint32_t* host = tokens.data<uint32_t>();

  std::vector<int> keep;
  for (size_t r = 0; r < rows_.size(); ++r) {
    SeqState& seq = *rows_[r].seq;
    uint32_t token = host[r];
    seq.generated += 1;
    uint32_t finish = OMLX_FINISH_NONE;
    if (seq.generated >= seq.max_tokens) finish = OMLX_FINISH_LENGTH;
    if (std::find(seq.stop_tokens.begin(), seq.stop_tokens.end(), token) !=
        seq.stop_tokens.end()) {
      finish = OMLX_FINISH_STOP;
    }
    events.push_back(StepEvent{rows_[r].uid, token, finish,
                               static_cast<uint32_t>(cache_.front().offset[r]),
                               current_logprobs_[r].data<float>()});
    if (finish == OMLX_FINISH_NONE) {
      keep.push_back(static_cast<int>(r));
    } else {
      detach(static_cast<int>(r));
    }
  }
  if (keep.size() < rows_.size()) keep_rows(keep);
}

void DecodeBatch::remove(uint64_t uid) {
  auto it = std::find_if(rows_.begin(), rows_.end(),
                         [uid](const Row& r) { return r.uid == uid; });
  int row = static_cast<int>(it - rows_.begin());
  detach(row);
  std::vector<int> keep;
  for (int r = 0; r < static_cast<int>(rows_.size()); ++r) {
    if (r != row) keep.push_back(r);
  }
  keep_rows(keep);
}

void DecodeBatch::detach(int row) {
  SeqState& seq = *rows_[row].seq;
  std::vector<mx::array> state;
  for (const BatchKVCache& c : cache_) {
    seq.cache.push_back(c.extract(row));
    state.push_back(*seq.cache.back().keys);
    state.push_back(*seq.cache.back().values);
  }
  mx::eval(state);
}

void DecodeBatch::keep_rows(const std::vector<int>& keep) {
  if (keep.empty()) {
    rows_.clear();
    cache_.clear();
    next_tokens_.reset();
    next_logprobs_.clear();
    return;
  }
  std::vector<Row> rows;
  std::vector<mx::array> logprobs;
  for (int r : keep) {
    rows.push_back(rows_[r]);
    logprobs.push_back(next_logprobs_[r]);
  }
  rows_ = std::move(rows);
  next_logprobs_ = std::move(logprobs);
  for (BatchKVCache& c : cache_) c.filter(keep);
  next_tokens_ = mx::take(*next_tokens_, mx::array(keep.data(), {static_cast<int>(keep.size())},
                                                 mx::int32), 0);
}

}  // namespace omlx
