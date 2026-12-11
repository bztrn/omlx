// SPDX-License-Identifier: Apache-2.0
#include "json.h"

#include <locale>
#include <sstream>

#include "error.h"

namespace omlx::json {

namespace {
constexpr int kMaxDepth = 64;

[[noreturn]] void kind_error(const char* wanted) {
  throw Error(OMLX_E_INVALID, std::string("json: value is not ") + wanted);
}
}  // namespace

bool Value::as_bool() const {
  if (kind_ != Kind::Bool) kind_error("a boolean");
  return bool_;
}

double Value::as_number() const {
  if (kind_ != Kind::Number) kind_error("a number");
  return number_;
}

const std::string& Value::as_string() const {
  if (kind_ != Kind::String) kind_error("a string");
  return string_;
}

const std::vector<Value>& Value::as_array() const {
  if (kind_ != Kind::Array) kind_error("an array");
  return items_;
}

const Value* Value::find(std::string_view key) const {
  if (kind_ != Kind::Object) return nullptr;
  for (const auto& [name, value] : members_) {
    if (name == key) return &value;
  }
  return nullptr;
}

class Parser {
 public:
  explicit Parser(std::string_view text) : text_(text) {}

  Value document() {
    Value v = value(0);
    skip_space();
    if (pos_ != text_.size()) fail("trailing characters");
    return v;
  }

 private:
  [[noreturn]] void fail(const char* what) const {
    throw Error(OMLX_E_INVALID,
                std::string("json: ") + what + " at byte " + std::to_string(pos_));
  }

  void skip_space() {
    while (pos_ < text_.size()) {
      char c = text_[pos_];
      if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
      ++pos_;
    }
  }

  bool consume(char c) {
    if (pos_ < text_.size() && text_[pos_] == c) {
      ++pos_;
      return true;
    }
    return false;
  }

  void expect_word(std::string_view word) {
    if (text_.substr(pos_, word.size()) != word) fail("unexpected token");
    pos_ += word.size();
  }

  Value value(int depth) {
    if (depth > kMaxDepth) fail("nesting too deep");
    skip_space();
    if (pos_ >= text_.size()) fail("unexpected end");
    Value v;
    char c = text_[pos_];
    if (c == '{') {
      ++pos_;
      v.kind_ = Value::Kind::Object;
      skip_space();
      if (consume('}')) return v;
      while (true) {
        skip_space();
        if (pos_ >= text_.size() || text_[pos_] != '"') fail("expected a member name");
        std::string name = string();
        skip_space();
        if (!consume(':')) fail("expected ':'");
        v.members_.emplace_back(std::move(name), value(depth + 1));
        skip_space();
        if (consume(',')) continue;
        if (consume('}')) return v;
        fail("expected ',' or '}'");
      }
    }
    if (c == '[') {
      ++pos_;
      v.kind_ = Value::Kind::Array;
      skip_space();
      if (consume(']')) return v;
      while (true) {
        v.items_.push_back(value(depth + 1));
        skip_space();
        if (consume(',')) continue;
        if (consume(']')) return v;
        fail("expected ',' or ']'");
      }
    }
    if (c == '"') {
      v.kind_ = Value::Kind::String;
      v.string_ = string();
      return v;
    }
    if (c == 't') {
      expect_word("true");
      v.kind_ = Value::Kind::Bool;
      v.bool_ = true;
      return v;
    }
    if (c == 'f') {
      expect_word("false");
      v.kind_ = Value::Kind::Bool;
      return v;
    }
    if (c == 'n') {
      expect_word("null");
      return v;
    }
    v.kind_ = Value::Kind::Number;
    v.number_ = number();
    return v;
  }

  unsigned hex4() {
    if (pos_ + 4 > text_.size()) fail("truncated \\u escape");
    unsigned code = 0;
    for (int i = 0; i < 4; ++i) {
      char c = text_[pos_++];
      code <<= 4;
      if (c >= '0' && c <= '9') {
        code |= static_cast<unsigned>(c - '0');
      } else if (c >= 'a' && c <= 'f') {
        code |= static_cast<unsigned>(c - 'a' + 10);
      } else if (c >= 'A' && c <= 'F') {
        code |= static_cast<unsigned>(c - 'A' + 10);
      } else {
        fail("bad \\u escape");
      }
    }
    return code;
  }

  static void append_utf8(std::string& out, unsigned cp) {
    if (cp < 0x80) {
      out.push_back(static_cast<char>(cp));
    } else if (cp < 0x800) {
      out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp < 0x10000) {
      out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    }
  }

  std::string string() {
    ++pos_;
    std::string out;
    while (true) {
      if (pos_ >= text_.size()) fail("unterminated string");
      char c = text_[pos_++];
      if (c == '"') return out;
      if (static_cast<unsigned char>(c) < 0x20) fail("control character in string");
      if (c != '\\') {
        out.push_back(c);
        continue;
      }
      if (pos_ >= text_.size()) fail("unterminated escape");
      char e = text_[pos_++];
      switch (e) {
        case '"': out.push_back('"'); break;
        case '\\': out.push_back('\\'); break;
        case '/': out.push_back('/'); break;
        case 'b': out.push_back('\b'); break;
        case 'f': out.push_back('\f'); break;
        case 'n': out.push_back('\n'); break;
        case 'r': out.push_back('\r'); break;
        case 't': out.push_back('\t'); break;
        case 'u': {
          unsigned cp = hex4();
          if (cp >= 0xD800 && cp <= 0xDBFF) {
            if (!(consume('\\') && consume('u'))) fail("lone surrogate");
            unsigned low = hex4();
            if (low < 0xDC00 || low > 0xDFFF) fail("lone surrogate");
            cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
          } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
            fail("lone surrogate");
          }
          append_utf8(out, cp);
          break;
        }
        default: fail("bad escape");
      }
    }
  }

  bool digits() {
    size_t start = pos_;
    while (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') ++pos_;
    return pos_ > start;
  }

  double number() {
    size_t start = pos_;
    consume('-');
    if (consume('0')) {
      if (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') fail("leading zero");
    } else if (!digits()) {
      fail("unexpected token");
    }
    if (consume('.') && !digits()) fail("bad fraction");
    if (pos_ < text_.size() && (text_[pos_] == 'e' || text_[pos_] == 'E')) {
      ++pos_;
      if (!consume('+')) consume('-');
      if (!digits()) fail("bad exponent");
    }
    std::istringstream in(std::string(text_.substr(start, pos_ - start)));
    in.imbue(std::locale::classic());
    double out = 0.0;
    in >> out;
    if (in.fail()) fail("number out of range");
    return out;
  }

  std::string_view text_;
  size_t pos_ = 0;
};

Value parse(std::string_view text) { return Parser(text).document(); }

}  // namespace omlx::json
