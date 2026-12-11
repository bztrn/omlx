// SPDX-License-Identifier: Apache-2.0
#include "kv_cache.h"

#include <algorithm>

namespace omlx {

namespace {

mx::array token_slice(const mx::array& a, int begin, int end) {
  return mx::slice(a, {0, 0, begin, 0}, {a.shape(0), a.shape(1), end, a.shape(3)});
}

mx::array int_vector(const std::vector<int>& v) {
  return mx::array(v.data(), {static_cast<int>(v.size())}, mx::int32);
}

}  // namespace

mx::array KVCache::rope(const nn::RoPE& rope, const mx::array& x) const {
  return rope(x, offset);
}

std::pair<mx::array, mx::array> KVCache::update_and_fetch(const mx::array& k,
                                                          const mx::array& v) {
  keys = keys ? mx::concatenate({*keys, k}, 2) : k;
  values = values ? mx::concatenate({*values, v}, 2) : v;
  offset += k.shape(2);
  return {*keys, *values};
}

AttentionMask KVCache::make_mask(int n) const {
  if (n == 1) return {"", std::nullopt};
  return {"causal", std::nullopt};
}

BatchKVCache BatchKVCache::from_single(const KVCache& cache) {
  BatchKVCache out;
  out.left_padding = {0};
  out.offset = {cache.offset};
  out.idx = cache.offset;
  if (cache.offset > 0) {
    out.keys = *cache.keys;
    out.values = *cache.values;
  }
  return out;
}

mx::array BatchKVCache::rope(const nn::RoPE& rope, const mx::array& x) const {
  return rope(x, int_vector(offset));
}

std::pair<mx::array, mx::array> BatchKVCache::update_and_fetch(const mx::array& k,
                                                               const mx::array& v) {
  int prev = idx;
  int n = k.shape(2);
  if (!keys || prev + n > keys->shape(2)) {
    int grow = ((kStep + n - 1) / kStep) * kStep;
    auto new_k = mx::zeros({k.shape(0), k.shape(1), grow, k.shape(3)}, k.dtype());
    auto new_v = mx::zeros({v.shape(0), v.shape(1), grow, v.shape(3)}, v.dtype());
    if (keys) {
      if (prev % kStep != 0) {
        keys = token_slice(*keys, 0, prev);
        values = token_slice(*values, 0, prev);
      }
      keys = mx::concatenate({*keys, new_k}, 2);
      values = mx::concatenate({*values, new_v}, 2);
    } else {
      keys = new_k;
      values = new_v;
    }
  }
  for (int& o : offset) o += n;
  idx += n;
  keys = mx::slice_update(*keys, k, mx::Shape{0, 0, prev, 0},
                          mx::Shape{keys->shape(0), keys->shape(1), idx, keys->shape(3)});
  values = mx::slice_update(*values, v, mx::Shape{0, 0, prev, 0},
                            mx::Shape{values->shape(0), values->shape(1), idx, values->shape(3)});
  return {token_slice(*keys, 0, idx), token_slice(*values, 0, idx)};
}

AttentionMask BatchKVCache::make_mask(int n) const {
  int batch = static_cast<int>(left_padding.size());
  auto rinds = mx::expand_dims(mx::arange(0, idx + n), 0);
  auto linds = mx::expand_dims(mx::arange(idx, idx + n), 1);
  auto causal = mx::greater_equal(linds, rinds);
  auto pad = mx::reshape(int_vector(left_padding), {batch, 1, 1, 1});
  return {"array", mx::logical_and(causal, mx::less_equal(pad, rinds))};
}

void BatchKVCache::extend(const BatchKVCache& other) {
  if (!keys && !other.keys) {
    left_padding.insert(left_padding.end(), other.left_padding.begin(),
                        other.left_padding.end());
    offset.insert(offset.end(), other.offset.begin(), other.offset.end());
    return;
  }
  const mx::array& ref = keys ? *keys : *other.keys;
  const mx::array& ref_v = values ? *values : *other.values;
  int max_idx = std::max(idx, other.idx);
  int max_size = std::max(keys ? keys->shape(2) : 0, other.keys ? other.keys->shape(2) : 0);

  auto padded = [&](const BatchKVCache& c, std::vector<int>& pad_out) {
    int rows = static_cast<int>(c.offset.size());
    auto k = c.keys ? *c.keys : mx::zeros({rows, ref.shape(1), 0, ref.shape(3)}, ref.dtype());
    auto v = c.values ? *c.values
                      : mx::zeros({rows, ref_v.shape(1), 0, ref_v.shape(3)}, ref_v.dtype());
    int left = max_idx - c.idx;
    int right = max_size - k.shape(2) - left;
    if (right < 0) {
      k = token_slice(k, 0, k.shape(2) + right);
      v = token_slice(v, 0, v.shape(2) + right);
      right = 0;
    }
    if (left != 0 || right != 0) {
      std::vector<std::pair<int, int>> width = {{0, 0}, {0, 0}, {left, right}, {0, 0}};
      k = mx::pad(k, width, mx::array(0, k.dtype()));
      v = mx::pad(v, width, mx::array(0, v.dtype()));
    }
    for (int p : c.left_padding) pad_out.push_back(p + left);
    return std::make_pair(k, v);
  };

  std::vector<int> new_padding;
  auto [ka, va] = padded(*this, new_padding);
  auto [kb, vb] = padded(other, new_padding);
  keys = mx::concatenate({ka, kb}, 0);
  values = mx::concatenate({va, vb}, 0);
  left_padding = std::move(new_padding);
  offset.insert(offset.end(), other.offset.begin(), other.offset.end());
  idx = max_idx;
}

void BatchKVCache::filter(const std::vector<int>& keep) {
  if (keys) {
    auto rows = int_vector(keep);
    keys = mx::take(*keys, rows, 0);
    values = mx::take(*values, rows, 0);
  }
  std::vector<int> new_offset;
  std::vector<int> new_padding;
  for (int r : keep) {
    new_offset.push_back(offset[r]);
    new_padding.push_back(left_padding[r]);
  }
  offset = std::move(new_offset);
  left_padding = std::move(new_padding);

  int min_pad = *std::min_element(left_padding.begin(), left_padding.end());
  if (min_pad > 0) {
    if (keys) {
      keys = token_slice(*keys, min_pad, keys->shape(2));
      values = token_slice(*values, min_pad, values->shape(2));
    }
    idx -= min_pad;
    for (int& p : left_padding) p -= min_pad;
  }
}

KVCache BatchKVCache::extract(int row) const {
  KVCache out;
  int pad = left_padding[row];
  out.offset = idx - pad;
  if (out.offset > 0) {
    auto take_row = [&](const mx::array& a) {
      return mx::contiguous(
          mx::slice(a, {row, 0, pad, 0}, {row + 1, a.shape(1), idx, a.shape(3)}));
    };
    out.keys = take_row(*keys);
    out.values = take_row(*values);
  }
  return out;
}

}  // namespace omlx
