// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <string>
#include <vector>

#include "error.h"
#include "json.h"

#define CHECK(cond)                                                              \
  do {                                                                           \
    if (!(cond)) {                                                               \
      std::fprintf(stderr, "%s:%d: CHECK(%s) failed\n", __FILE__, __LINE__, #cond); \
      std::exit(1);                                                              \
    }                                                                            \
  } while (0)

#define CHECK_THROWS(expr, status)                                               \
  do {                                                                           \
    bool caught = false;                                                         \
    try {                                                                        \
      (void)(expr);                                                              \
    } catch (const omlx::Error& e) {                                             \
      caught = e.code() == (status);                                             \
    }                                                                            \
    if (!caught) {                                                               \
      std::fprintf(stderr, "%s:%d: %s did not throw %s\n", __FILE__, __LINE__, #expr, \
                   #status);                                                     \
      std::exit(1);                                                              \
    }                                                                            \
  } while (0)

inline std::string golden_path(const std::string& name) {
  return std::string(OMLX_GOLDEN_DIR) + "/" + name;
}

inline std::vector<omlx::json::Value> read_jsonl(const std::string& name) {
  std::ifstream in(golden_path(name));
  CHECK(in.good());
  std::vector<omlx::json::Value> out;
  std::string line;
  while (std::getline(in, line)) out.push_back(omlx::json::parse(line));
  CHECK(!out.empty());
  return out;
}

inline std::vector<uint32_t> tokens_of(const omlx::json::Value& v) {
  std::vector<uint32_t> out;
  for (const auto& item : v.as_array()) out.push_back(static_cast<uint32_t>(item.as_number()));
  return out;
}

inline std::vector<float> floats_of(const omlx::json::Value& v) {
  std::vector<float> out;
  for (const auto& item : v.as_array()) out.push_back(static_cast<float>(item.as_number()));
  return out;
}
