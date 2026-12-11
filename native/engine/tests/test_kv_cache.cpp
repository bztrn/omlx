// SPDX-License-Identifier: Apache-2.0
#include <vector>

#include "check.h"
#include "kv_cache.h"

namespace mx = mlx::core;
using omlx::BatchKVCache;
using omlx::KVCache;

/** A cache of `len` tokens whose entries are base, base + 1, ... in storage order. */
static KVCache filled(int len, float base) {
  KVCache cache;
  auto values = mx::reshape(mx::arange(base, base + 2.0 * len * 2.0, 1.0, mx::float32),
                            {1, 2, len, 2});
  cache.update_and_fetch(values, mx::negative(values));
  return cache;
}

static std::vector<float> host(const mx::array& a) {
  mx::array flat = mx::reshape(mx::contiguous(a), {-1});
  mx::eval(flat);
  return std::vector<float>(flat.data<float>(), flat.data<float>() + flat.size());
}

static std::vector<bool> host_bool(const mx::array& a) {
  mx::array flat = mx::reshape(mx::astype(a, mx::uint8), {-1});
  mx::eval(flat);
  return std::vector<bool>(flat.data<uint8_t>(), flat.data<uint8_t>() + flat.size());
}

static void single_cache_appends_tokens() {
  KVCache cache = filled(3, 0.0f);
  CHECK(cache.offset == 3);
  CHECK(cache.make_mask(1).mode == "");
  CHECK(cache.make_mask(4).mode == "causal");
  auto extra = mx::full({1, 2, 2, 2}, 9.0f, mx::float32);
  auto [keys, values] = cache.update_and_fetch(extra, extra);
  CHECK(cache.offset == 5);
  CHECK(keys.shape() == mx::Shape({1, 2, 5, 2}));
  CHECK(host(keys) == std::vector<float>({0, 1, 2, 3, 4, 5, 9, 9, 9, 9,
                                          6, 7, 8, 9, 10, 11, 9, 9, 9, 9}));
}

static void batch_cache_grows_in_steps() {
  BatchKVCache batch = BatchKVCache::from_single(filled(3, 0.0f));
  CHECK(batch.idx == 3);
  CHECK(batch.offset == std::vector<int>({3}));
  CHECK(batch.left_padding == std::vector<int>({0}));
  auto one = mx::full({1, 2, 1, 2}, 7.0f, mx::float32);
  auto [keys, values] = batch.update_and_fetch(one, one);
  CHECK(batch.idx == 4);
  CHECK(batch.offset == std::vector<int>({4}));
  CHECK(batch.keys->shape(2) == 3 + BatchKVCache::kStep);
  CHECK(keys.shape() == mx::Shape({1, 2, 4, 2}));
  CHECK(host(keys) == std::vector<float>({0, 1, 2, 3, 4, 5, 7, 7, 6, 7, 8, 9, 10, 11, 7, 7}));
  CHECK(host(values) ==
        std::vector<float>({-0.0f, -1, -2, -3, -4, -5, 7, 7, -6, -7, -8, -9, -10, -11, 7, 7}));
}

static void empty_single_cache_becomes_an_empty_row() {
  BatchKVCache batch = BatchKVCache::from_single(KVCache{});
  CHECK(!batch.keys);
  CHECK(batch.idx == 0);
  CHECK(batch.offset == std::vector<int>({0}));
  auto one = mx::full({1, 2, 1, 2}, 7.0f, mx::float32);
  batch.update_and_fetch(one, one);
  CHECK(batch.idx == 1);
  CHECK(batch.keys->shape(2) == BatchKVCache::kStep);
}

static void extend_right_aligns_rows() {
  BatchKVCache batch = BatchKVCache::from_single(filled(5, 0.0f));
  batch.extend(BatchKVCache::from_single(filled(2, 100.0f)));
  CHECK(batch.idx == 5);
  CHECK(batch.left_padding == std::vector<int>({0, 3}));
  CHECK(batch.offset == std::vector<int>({5, 2}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 5, 2}));
  auto row1 = mx::slice(*batch.keys, {1, 0, 0, 0}, {2, 2, 5, 2});
  CHECK(host(row1) == std::vector<float>({0, 0, 0, 0, 0, 0, 100, 101, 102, 103,
                                          0, 0, 0, 0, 0, 0, 104, 105, 106, 107}));

  auto mask = batch.make_mask(1);
  CHECK(mask.mode == "array");
  CHECK(mask.values->shape() == mx::Shape({2, 1, 1, 6}));
  CHECK(host_bool(*mask.values) == std::vector<bool>({true, true, true, true, true, true,
                                                      false, false, false, true, true, true}));
}

static void extend_handles_an_empty_side() {
  BatchKVCache batch = BatchKVCache::from_single(KVCache{});
  batch.extend(BatchKVCache::from_single(filled(2, 0.0f)));
  CHECK(batch.idx == 2);
  CHECK(batch.left_padding == std::vector<int>({2, 0}));
  CHECK(batch.offset == std::vector<int>({0, 2}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 2, 2}));

  BatchKVCache both = BatchKVCache::from_single(KVCache{});
  both.extend(BatchKVCache::from_single(KVCache{}));
  CHECK(!both.keys);
  CHECK(both.left_padding == std::vector<int>({0, 0}));
  CHECK(both.offset == std::vector<int>({0, 0}));
}

static void filter_drops_rows_and_shared_padding() {
  BatchKVCache batch = BatchKVCache::from_single(filled(5, 0.0f));
  batch.extend(BatchKVCache::from_single(filled(2, 100.0f)));
  batch.extend(BatchKVCache::from_single(filled(4, 200.0f)));
  CHECK(batch.left_padding == std::vector<int>({0, 3, 1}));

  batch.filter({1, 2});
  CHECK(batch.idx == 4);
  CHECK(batch.left_padding == std::vector<int>({2, 0}));
  CHECK(batch.offset == std::vector<int>({2, 4}));
  CHECK(batch.keys->shape() == mx::Shape({2, 2, 4, 2}));

  KVCache row = batch.extract(0);
  CHECK(row.offset == 2);
  CHECK(host(*row.keys) == std::vector<float>({100, 101, 102, 103, 104, 105, 106, 107}));
  CHECK(host(*row.values) ==
        std::vector<float>({-100, -101, -102, -103, -104, -105, -106, -107}));
  KVCache other = batch.extract(1);
  CHECK(other.offset == 4);
  CHECK(host(*other.keys)[0] == 200.0f);
}

int main() {
  single_cache_appends_tokens();
  batch_cache_grows_in_steps();
  empty_single_cache_becomes_an_empty_row();
  extend_right_aligns_rows();
  extend_handles_an_empty_side();
  filter_drops_rows_and_shared_padding();
  std::puts("test_kv_cache ok");
  return 0;
}
