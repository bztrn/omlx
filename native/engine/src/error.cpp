// SPDX-License-Identifier: Apache-2.0
#include "error.h"

namespace omlx {

namespace {
thread_local std::string g_last_error;
}

const char* last_error() noexcept { return g_last_error.c_str(); }

void set_last_error(const char* message) noexcept {
  try {
    g_last_error = message;
  } catch (...) {
    g_last_error.clear();
  }
}

}  // namespace omlx
