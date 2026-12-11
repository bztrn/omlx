// SPDX-License-Identifier: Apache-2.0
#include "nn.h"

namespace omlx::nn {

mx::array Linear::operator()(const mx::array& x) const {
  if (bias) return mx::addmm(*bias, x, mx::transpose(weight));
  return mx::matmul(x, mx::transpose(weight));
}

mx::array Embedding::operator()(const mx::array& ids) const { return mx::take(weight, ids, 0); }

mx::array Embedding::as_linear(const mx::array& x) const {
  return mx::matmul(x, mx::transpose(weight));
}

mx::array RMSNorm::operator()(const mx::array& x) const {
  return mx::fast::rms_norm(x, weight, eps);
}

mx::array RoPE::operator()(const mx::array& x, int offset) const {
  return mx::fast::rope(x, dims, traditional, base, scale, offset);
}

mx::array RoPE::operator()(const mx::array& x, const mx::array& offsets) const {
  return mx::fast::rope(x, dims, traditional, base, scale, offsets);
}

mx::array silu(const mx::array& x) { return mx::multiply(x, mx::sigmoid(x)); }

}  // namespace omlx::nn
