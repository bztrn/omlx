// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "mlx/mlx.h"
#include "nn.h"

namespace omlx {

namespace mx = mlx::core;

struct AttentionMask {
  std::string mode;
  std::optional<mx::array> values;
};

/** What one attention layer needs from its cache during a forward pass. */
class LayerCache {
 public:
  virtual ~LayerCache() = default;
  virtual mx::array rope(const nn::RoPE& rope, const mx::array& x) const = 0;
  virtual std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                           const mx::array& values) = 0;
  virtual AttentionMask make_mask(int n) const = 0;
};

/** Cache of one sequence for one layer: keys and values of shape [1, H, offset, D]. */
class KVCache final : public LayerCache {
 public:
  std::optional<mx::array> keys;
  std::optional<mx::array> values;
  int offset = 0;

  mx::array rope(const nn::RoPE& rope, const mx::array& x) const override;
  std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                   const mx::array& values) override;
  AttentionMask make_mask(int n) const override;
};

/**
 * Cache of the decode batch for one layer. Rows are right-aligned at idx;
 * row b holds idx - left_padding[b] tokens. Same layout and growth as
 * mlx-lm's BatchKVCache.
 */
class BatchKVCache final : public LayerCache {
 public:
  static constexpr int kStep = 256;

  std::optional<mx::array> keys;
  std::optional<mx::array> values;
  std::vector<int> left_padding;
  std::vector<int> offset;
  int idx = 0;

  static BatchKVCache from_single(const KVCache& cache);

  mx::array rope(const nn::RoPE& rope, const mx::array& x) const override;
  std::pair<mx::array, mx::array> update_and_fetch(const mx::array& keys,
                                                   const mx::array& values) override;
  AttentionMask make_mask(int n) const override;

  void extend(const BatchKVCache& other);
  void filter(const std::vector<int>& keep);
  KVCache extract(int row) const;
};

}  // namespace omlx
