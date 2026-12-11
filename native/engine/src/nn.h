// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <optional>

#include "mlx/mlx.h"

namespace omlx::nn {

namespace mx = mlx::core;

struct Linear {
  mx::array weight;
  std::optional<mx::array> bias;
  mx::array operator()(const mx::array& x) const;
};

struct Embedding {
  mx::array weight;
  mx::array operator()(const mx::array& ids) const;
  mx::array as_linear(const mx::array& x) const;
};

struct RMSNorm {
  mx::array weight;
  float eps;
  mx::array operator()(const mx::array& x) const;
};

struct RoPE {
  int dims;
  bool traditional;
  float base;
  float scale;
  mx::array operator()(const mx::array& x, int offset) const;
  /** One offset per batch row. */
  mx::array operator()(const mx::array& x, const mx::array& offsets) const;
};

mx::array silu(const mx::array& x);

}  // namespace omlx::nn
