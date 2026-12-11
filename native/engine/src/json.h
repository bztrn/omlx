// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace omlx::json {

class Value {
 public:
  enum class Kind { Null, Bool, Number, String, Array, Object };

  Kind kind() const { return kind_; }
  bool is_null() const { return kind_ == Kind::Null; }

  /** Typed accessors throw Error(OMLX_E_INVALID) on a kind mismatch. */
  bool as_bool() const;
  double as_number() const;
  const std::string& as_string() const;
  const std::vector<Value>& as_array() const;

  /** Member of an object, or nullptr when absent or when this is not an object. */
  const Value* find(std::string_view key) const;

 private:
  friend class Parser;
  Kind kind_ = Kind::Null;
  bool bool_ = false;
  double number_ = 0.0;
  std::string string_;
  std::vector<Value> items_;
  std::vector<std::pair<std::string, Value>> members_;
};

/** Parses one JSON document. Throws Error(OMLX_E_INVALID) naming the byte offset. */
Value parse(std::string_view text);

}  // namespace omlx::json
