// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <new>
#include <stdexcept>
#include <string>

#include "omlx_engine.h"

namespace omlx {

class Error : public std::runtime_error {
 public:
  Error(omlx_status code, const std::string& message)
      : std::runtime_error(message), code_(code) {}
  omlx_status code() const noexcept { return code_; }

 private:
  omlx_status code_;
};

const char* last_error() noexcept;
void set_last_error(const char* message) noexcept;

template <typename F>
omlx_status guard(F&& body) noexcept {
  try {
    body();
    set_last_error("");
    return OMLX_OK;
  } catch (const Error& e) {
    set_last_error(e.what());
    return e.code();
  } catch (const std::bad_alloc&) {
    set_last_error("out of memory");
    return OMLX_E_OOM;
  } catch (const std::exception& e) {
    set_last_error(e.what());
    return OMLX_E_INTERNAL;
  } catch (...) {
    set_last_error("unknown failure");
    return OMLX_E_INTERNAL;
  }
}

}  // namespace omlx
