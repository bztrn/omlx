// SPDX-License-Identifier: Apache-2.0
#include <cmath>
#include <map>
#include <string>

#include "check.h"
#include "omlx_engine.h"

using omlx::json::Value;

#define CHECK_OK(call)                                                            \
  do {                                                                            \
    omlx_status status_ = (call);                                                 \
    if (status_ != OMLX_OK) {                                                     \
      std::fprintf(stderr, "%s:%d: %s returned %d: %s\n", __FILE__, __LINE__, #call, \
                   status_, omlx_last_error());                                   \
      std::exit(1);                                                               \
    }                                                                             \
  } while (0)

static omlx_engine* load_engine(const std::string& name) {
  std::string dir = golden_path(name);
  omlx_load_params params{sizeof(omlx_load_params), 0, dir.c_str()};
  omlx_engine* engine = nullptr;
  CHECK_OK(omlx_engine_load(&params, &engine));
  return engine;
}

static omlx_seq* new_seq(omlx_engine* engine, uint32_t max_tokens,
                         const std::vector<uint32_t>& stop = {}, float temperature = 0.0f,
                         uint64_t seed = 0) {
  omlx_seq_params params{sizeof(omlx_seq_params), max_tokens, temperature, 0, seed,
                         stop.data(), stop.size()};
  omlx_seq* seq = nullptr;
  CHECK_OK(omlx_seq_new(engine, &params, &seq));
  return seq;
}

/** Prefills all but the last prompt token and inserts the sequence with the last one. */
static uint64_t start(omlx_engine* engine, omlx_seq* seq, const std::vector<uint32_t>& prompt) {
  if (prompt.size() > 1) {
    omlx_prefill_result result{sizeof(omlx_prefill_result), 0};
    CHECK_OK(omlx_prefill(seq, prompt.data(), prompt.size() - 1, &result));
    CHECK(result.cache_tokens == prompt.size() - 1);
  }
  uint64_t uid = 0;
  CHECK_OK(omlx_batch_insert(engine, seq, prompt.back(), &uid));
  return uid;
}

static std::vector<omlx_token_event> step(omlx_engine* engine) {
  std::vector<omlx_token_event> events(8);
  size_t n = 0;
  CHECK_OK(omlx_decode_step(engine, events.data(), events.size(), &n));
  events.resize(n);
  return events;
}

static uint32_t finish_code(const Value& v) {
  if (v.is_null()) return OMLX_FINISH_NONE;
  return v.as_string() == "stop" ? OMLX_FINISH_STOP : OMLX_FINISH_LENGTH;
}

static void greedy_matches_mlx_lm() {
  Value golden = read_jsonl("greedy.jsonl").at(0);
  std::vector<uint32_t> prompt = tokens_of(*golden.find("prompt"));
  std::vector<uint32_t> want = tokens_of(*golden.find("tokens"));
  const auto& want_logprobs = golden.find("logprobs")->as_array();
  CHECK(want.size() == 80);
  CHECK(want_logprobs.size() == 4);

  omlx_engine* engine = load_engine("model");
  omlx_seq* seq = new_seq(engine, 80);
  uint64_t uid = start(engine, seq, prompt);
  for (size_t i = 0; i < want.size(); ++i) {
    auto events = step(engine);
    CHECK(events.size() == 1);
    CHECK(events[0].struct_size == sizeof(omlx_token_event));
    CHECK(events[0].uid == uid);
    CHECK(events[0].token == want[i]);
    CHECK(events[0].cache_tokens == prompt.size() + i + 1);
    CHECK(events[0].finish == (i + 1 == want.size() ? OMLX_FINISH_LENGTH : OMLX_FINISH_NONE));
    if (i < want_logprobs.size()) {
      std::vector<float> expected = floats_of(want_logprobs[i]);
      CHECK(expected.size() == 64);
      for (size_t t = 0; t < expected.size(); ++t) {
        CHECK(std::fabs(events[0].logprobs[t] - expected[t]) < 1e-4f);
      }
    }
  }
  CHECK(step(engine).empty());
  CHECK_OK(omlx_seq_free(seq));
  CHECK_OK(omlx_engine_free(engine));
}

static void staggered_batch_matches_mlx_lm() {
  std::map<uint64_t, std::vector<uint32_t>> prompts;
  std::map<uint64_t, omlx_seq*> seqs;
  omlx_engine* engine = load_engine("model");
  size_t calls = 0;
  size_t steps_with_events = 0;
  size_t widest = 0;

  for (const Value& record : read_jsonl("batch.jsonl")) {
    if (record.find("record")->as_string() == "sequence") {
      uint64_t uid = static_cast<uint64_t>(record.find("uid")->as_number());
      prompts[uid] = tokens_of(*record.find("prompt"));
      seqs[uid] = new_seq(engine, static_cast<uint32_t>(record.find("max_tokens")->as_number()),
                          tokens_of(*record.find("stop_tokens")));
      continue;
    }
    for (uint32_t uid : tokens_of(*record.find("remove"))) {
      omlx_seq* detached = nullptr;
      CHECK_OK(omlx_batch_remove(engine, uid, &detached));
      CHECK(detached == seqs[uid]);
    }
    auto events = step(engine);
    const auto& want = record.find("events")->as_array();
    CHECK(events.size() == want.size());
    for (size_t i = 0; i < want.size(); ++i) {
      CHECK(events[i].uid == static_cast<uint64_t>(want[i].find("uid")->as_number()));
      CHECK(events[i].token == static_cast<uint32_t>(want[i].find("token")->as_number()));
      CHECK(events[i].finish == finish_code(*want[i].find("finish")));
    }
    for (uint32_t uid : tokens_of(*record.find("insert"))) {
      CHECK(start(engine, seqs[uid], prompts[uid]) == uid);
    }
    ++calls;
    steps_with_events += events.empty() ? 0 : 1;
    widest = std::max(widest, events.size());
  }
  CHECK(calls == 84);
  CHECK(steps_with_events == 80);
  CHECK(widest == 3);
  for (auto& [uid, seq] : seqs) CHECK_OK(omlx_seq_free(seq));
  CHECK_OK(omlx_engine_free(engine));
}

static void seeded_temperature_matches_the_reference_key_chain() {
  Value golden = read_jsonl("sampled.jsonl").at(0);
  std::vector<uint32_t> prompt = tokens_of(*golden.find("prompt"));
  std::vector<uint32_t> want = tokens_of(*golden.find("tokens"));
  CHECK(want.size() == 40);

  omlx_engine* engine = load_engine("model");
  for (int run = 0; run < 2; ++run) {
    omlx_seq* seq = new_seq(engine, 40, {},
                            static_cast<float>(golden.find("temperature")->as_number()),
                            static_cast<uint64_t>(golden.find("seed")->as_number()));
    start(engine, seq, prompt);
    for (uint32_t token : want) {
      auto events = step(engine);
      CHECK(events.size() == 1);
      CHECK(events[0].token == token);
    }
    CHECK_OK(omlx_seq_free(seq));
  }
  CHECK_OK(omlx_engine_free(engine));
}

static void mixed_greedy_and_sampled_rows_keep_their_own_tokens() {
  Value greedy = read_jsonl("greedy.jsonl").at(0);
  Value sampled = read_jsonl("sampled.jsonl").at(0);
  std::vector<uint32_t> greedy_want = tokens_of(*greedy.find("tokens"));
  std::vector<uint32_t> sampled_want = tokens_of(*sampled.find("tokens"));

  omlx_engine* engine = load_engine("model");
  omlx_seq* g = new_seq(engine, 80);
  omlx_seq* s = new_seq(engine, 40, {}, static_cast<float>(sampled.find("temperature")->as_number()),
                        static_cast<uint64_t>(sampled.find("seed")->as_number()));
  uint64_t greedy_uid = start(engine, g, tokens_of(*greedy.find("prompt")));
  uint64_t sampled_uid = start(engine, s, tokens_of(*sampled.find("prompt")));
  std::vector<uint32_t> greedy_got;
  std::vector<uint32_t> sampled_got;
  for (size_t i = 0; i < greedy_want.size(); ++i) {
    for (const omlx_token_event& e : step(engine)) {
      (e.uid == greedy_uid ? greedy_got : sampled_got).push_back(e.token);
      CHECK(e.uid == greedy_uid || e.uid == sampled_uid);
    }
  }
  CHECK(greedy_got == greedy_want);
  CHECK(sampled_got == sampled_want);
  CHECK_OK(omlx_seq_free(g));
  CHECK_OK(omlx_seq_free(s));
  CHECK_OK(omlx_engine_free(engine));
}

int main() {
  greedy_matches_mlx_lm();
  staggered_batch_matches_mlx_lm();
  seeded_temperature_matches_the_reference_key_chain();
  mixed_greedy_and_sampled_rows_keep_their_own_tokens();
  std::puts("test_engine_parity ok");
  return 0;
}
