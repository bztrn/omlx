// SPDX-License-Identifier: Apache-2.0
#include <string>

#include "check.h"

using omlx::json::parse;
using omlx::json::Value;

static void parses_every_kind() {
  Value doc = parse(
      " {\"a\": 1, \"b\": [true, false, null], \"c\": {\"d\": \"x\\n\\u00e9\\ud83d\\ude00\\/\"},"
      " \"e\": -1.5e-3, \"f\": 1e-05} ");
  CHECK(doc.kind() == Value::Kind::Object);
  CHECK(doc.find("a")->as_number() == 1.0);
  const auto& b = doc.find("b")->as_array();
  CHECK(b.size() == 3);
  CHECK(b[0].as_bool() == true);
  CHECK(b[1].as_bool() == false);
  CHECK(b[2].is_null());
  CHECK(doc.find("c")->find("d")->as_string() == "x\n\xC3\xA9\xF0\x9F\x98\x80/");
  CHECK(doc.find("e")->as_number() == -0.0015);
  CHECK(doc.find("f")->as_number() == 1e-05);
  CHECK(doc.find("missing") == nullptr);
  CHECK(doc.find("a")->find("x") == nullptr);
}

static void rejects_malformed_documents() {
  const char* bad[] = {"",      "{",        "[1,]",          "{\"a\":1,}", "01",  "1.",
                       "1e",    "\"\\x\"",  "\"\\ud800\"",   "nul",        "1 2", "{\"a\" 1}",
                       "{1:2}", "\"abc",    "\"a\tb\"",      "-",          "[1 2]"};
  for (const char* text : bad) CHECK_THROWS(parse(text), OMLX_E_INVALID);
}

static void limits_nesting() {
  std::string ok = std::string(64, '[') + std::string(64, ']');
  CHECK(parse(ok).kind() == Value::Kind::Array);
  std::string deep = std::string(100000, '[');
  CHECK_THROWS(parse(deep), OMLX_E_INVALID);
}

static void typed_access_checks_the_kind() {
  Value doc = parse("{\"n\": 3, \"s\": \"x\"}");
  CHECK_THROWS(doc.find("n")->as_string(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_number(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_bool(), OMLX_E_INVALID);
  CHECK_THROWS(doc.find("s")->as_array(), OMLX_E_INVALID);
}

int main() {
  parses_every_kind();
  rejects_malformed_documents();
  limits_nesting();
  typed_access_checks_the_kind();
  std::puts("test_json ok");
  return 0;
}
