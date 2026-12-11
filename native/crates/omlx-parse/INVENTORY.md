<!-- SPDX-License-Identifier: Apache-2.0 -->
# omlx-parse inventory

Source of truth for what the crate ports. Line numbers are `omlx/api/*.py` at base commit 5e83f23.

## In scope

| Python (file:line) | Rust | Task | Golden |
|---|---|---|---|
| thinking.py:29 `normalize_think_tags` | `thinking::normalize_think_tags` | 4 | thinking/normalize_think_tags |
| thinking.py:45-114 tokenizer helpers | `thinking::ThinkingTokenizer` + private helpers | 4 | via callers |
| thinking.py:115 `final_turn_start` | `thinking::final_turn_start` | 4 | thinking/final_turn_start |
| thinking.py:132 `leading_thinking_only` | `thinking::leading_thinking_only` | 4 | thinking/leading_thinking_only |
| thinking.py:147 `prompt_opens_thinking` | `thinking::prompt_opens_thinking` | 4 | thinking/prompt_opens_thinking |
| thinking.py:202,302 `extract_thinking`, `_extract_leading_thinking` | `thinking::extract_thinking` | 4 | thinking/extract_thinking |
| thinking.py:322-520 `ThinkingParser` | `thinking::ThinkingParser` | 4 | thinking/parser_sessions, parser_chunkings |
| tool_calling.py:106 `_serialize_tool_call_arguments` | `tools::coerce::serialize_tool_call_arguments` | 5 | tool_calls/_serialize_tool_call_arguments |
| tool_calling.py:156 `_build_tool_call` | `tools::coerce::build_tool_call` | 5 | via callers |
| tool_calling.py:189 `ToolCallExtraction` | `tools::ToolCallExtraction` | 5 | via callers |
| tool_calling.py:208-354 coercion helpers | private in `tools::coerce` | 5 | via callers |
| tool_calling.py:274 `_repair_json_value` | `tools::coerce::repair_json_value` | 5 | tool_calls/_repair_json_value |
| tool_calling.py:355 `_coerce_param_value` | `tools::coerce::coerce_param_value` | 5 | tool_calls/_coerce_param_value |
| tool_calling.py:492 `_json_value_end` | `tools::spans::json_value_end` | 6 | tool_calls/_json_value_end |
| tool_calling.py:535-752 XML boundaries, naked functions | `tools::spans` | 6 | tool_calls/_wrap_naked_function_calls |
| tool_calling.py:753 `repair_parameter_open_tags` | `tools::spans::repair_parameter_open_tags` | 6 | tool_calls/repair_parameter_open_tags |
| tool_calling.py:758-858 parameter and attribute iterators | `tools::spans` | 6 | via callers |
| tool_calling.py:859-958 marker spans | `tools::spans::{marker_payloads, strip_marker_spans}` | 6 | tool_calls/_marker_payloads, _strip_marker_spans |
| tool_calling.py:959 `_parse_xml_tool_calls` | `tools::dialects::parse_xml_tool_calls` | 7 | tool_calls/_parse_xml_tool_calls |
| tool_calling.py:1070 `_parse_namespaced_tool_calls` | `tools::dialects::parse_namespaced_tool_calls` | 7 | tool_calls/_parse_namespaced_tool_calls |
| tool_calling.py:1118 `_parse_attribute_function_tool_calls` | `tools::dialects::parse_attribute_function_tool_calls` | 7 | tool_calls/_parse_attribute_function_tool_calls |
| tool_calling.py:1195 `_parse_hermes_tool_calls` | `tools::dialects::parse_hermes_tool_calls` | 7 | tool_calls/_parse_hermes_tool_calls |
| tool_calling.py:1295 `_parse_bracket_tool_calls` | `tools::dialects::parse_bracket_tool_calls` | 7 | tool_calls/_parse_bracket_tool_calls |
| tool_calling.py:1380-1896 Gemma4 args | `tools::gemma4` | 8 | tool_calls/_gemma4_args_to_json_robust |
| tool_calling.py:1897 `_parse_gemma4_tool_call_fallback` | `tools::gemma4::parse_gemma4_tool_call_fallback` | 8 | tool_calls/_parse_gemma4_tool_call_fallback |
| tool_calling.py:1966 `_remap_tool_call_names` | `tools::gemma4::remap_tool_call_names` | 8 | tool_calls/_remap_tool_call_names |
| tool_calling.py:2009 `_parse_k2_tool_calls` | `tools::gemma4::parse_k2_tool_calls` | 8 | via callers |
| tool_calling.py:2030-2352 `parse_tool_calls` | `tools::parse::parse_tool_calls` | 10 | tool_calls/parse_tool_calls |
| tool_calling.py:2355 `sanitize_tool_call_markup` | `tools::parse::sanitize_tool_call_markup` | 10 | tool_calls/sanitize_tool_call_markup |
| tool_calling.py:2376,2389 `_extract_tool_names`, `_opens_call` | `tools::{extract_tool_names, opens_call}` | 5 | via callers |
| tool_calling.py:2396 `parse_qwen_tool_calls` | `tools::parse::parse_qwen_tool_calls` | 10 | tool_calls/parse_qwen_tool_calls |
| tool_calling.py:2516 `extract_tool_calls_with_thinking` | `tools::parse::extract_tool_calls_with_thinking` | 10 | tool_calls/extract_tool_calls_with_thinking |
| tool_calling.py:2656 `parse_tool_calls_with_thinking_fallback` | `tools::parse::parse_tool_calls_with_thinking_fallback` | 10 | tool_calls/parse_tool_calls_with_thinking_fallback |
| tool_calling.py:2689 `ToolCallStreamSegment` | `stream_filter::StreamSegment` | 9 | stream_filter/* |
| tool_calling.py:2696-3868 `ToolCallStreamFilter` | `stream_filter::ToolCallStreamFilter` | 9 | stream_filter/sessions, chunkings |

## Out of scope

| Python | Reason |
|---|---|
| thinking.py:522 `ThinkingBudgetProcessor` | ruling R4: logits processor, stays with the engine |
| tool_calling.py:39,53 `_template_safe_description`, `_copy_schema_with_template_defaults`; `convert_tools_for_template`, `enrich_tool_params_for_gemma4`, `restore_gemma4_param_names`, `format_tool_call_for_message` | prompt-side template helpers, not output parsing |
| `validate_json_schema`, `extract_json_from_text`, `_extract_json_span`, `parse_json_output`, `build_json_system_prompt` | structured-output helpers, not tool-call parsing |
| `tokenizer.tool_parser` (mlx-lm and mlx-vlm parsers: qwen3_coder, json_tools, gemma4, mistral, pythonic, deepseek_v41) | ruling R5: external callable, reached through `tools::ExternalParsers::native`, replayed from transcripts in goldens |
| `omlx/patches/**` parsers, including `omlx.patches.k2_horizon.tool_parser.parse_tool_groups` | ruling R5: external callable, reached through `tools::ExternalParsers::k2_groups` |

## Accepted divergences

- Lone surrogate code points cannot exist in Rust `String`: a JSON `\ud800` escape without a pair decodes to U+FFFD. Goldens contain none (the extractor refuses them).
- `ast` features outside the subset the parsers can observe (lambda, comprehensions, f-strings, await, yield, walrus) are `SyntaxError` for `py::expr::parse_eval`; `parse_eval_classified` reports a parse that stops at one of them as `Unsupported` and every other failure as `Invalid`. A Hermes payload that stops at such syntax is parsed element by element: an element that is `Invalid` drops every call, as Python's `ast.parse` does, and a call whose keyword values use that syntax keeps the value's trimmed source text where Python stores `ast.unparse` of it. Remaining differences:
  - `ast.unparse` normalizes quotes and spacing: `write(a=f"ls {d}")` gives `{"a": "f\"ls {d}\""}` in Rust and `{"a": "f'ls {d}'"}` in Python; `lambda:1` stays `lambda:1` where Python gives `lambda: 1`.
  - A syntax error inside or after unsupported syntax in the same argument value, or in an element that is not a plain `name(...)` call, is not detected: `[f(a=lambda: 1 +), g(b=2)]` keeps `f {"a": "lambda: 1 +"}` and `g` in Rust, where Python's `ast.parse` fails and keeps no call.
- Python recursion limits are matched at the thresholds measured on Python 3.12.3 from a shallow stack (JSON 9997 levels, `ast.parse` 200 brackets, `ast.unparse` 330 nested binary operations); deeper stacks in the server may hit Python's limit earlier.
- `sanitize_tool_call_markup` with a K2 tokenizer (`<ifm|tool_calls>`) builds its stream filter with `NoExternalParsers`, so a pending K2 envelope at `finish()` is kept as raw text where Python strips it through `parse_tool_groups`. Goldens contain none (every recorded `k2` transcript of that function is empty).
- Schema validation of a recovered `parse_qwen_tool_calls` call follows `jsonschema.validate(instance, schema)` without a format checker: `format` is never asserted, the draft is the one Python's `validator_for` picks (an unknown or `https://` draft-07 `$schema` gets the latest draft), and `pattern` runs on fancy-regex in its own syntax. Remaining differences, each with one example:
  - `$` matches before a final newline in Python only: `^abc$` against `"abc\n"` passes in Python and fails in Rust.
  - `\Z` is the absolute end in Python and allows trailing newlines in fancy-regex: `^[a-z]+\Z` against `"abc\n"` fails in Python and passes in Rust.
  - `\w` includes combining marks in Rust only: `^\w+$` against `"á"` fails in Python and passes in Rust.
  - Syntax Python `re` rejects (a `SchemaError`, so `malformed`) but fancy-regex accepts: `\p{L}`.
  - `$schema` draft-03 is validated as draft 4 (the crate has no draft 3): a draft-03 `"required": true` on a property is `malformed` in Rust and accepted in Python.
  - `$schema` spellings Python's `urlsplit` normalizes beyond an empty trailing `#` (an upper-case scheme, an empty `?`, leading spaces) get the latest draft in Rust.
- A recovered `parse_qwen_tool_calls` call whose argument decodes to NaN or an infinity is rejected by the Rust schema check (JSON for jsonschema has no non-finite numbers) and accepted by Python: `<tool_call>\n<function=get_weather>\n<parameter=n>\nNaN\n</parameter>\n</function>` with `n` of type `number` at `finish_reason="stop"` gives `get_weather {"n": NaN}` in Python and no call with `["malformed"]` in Rust. The same holds for `Infinity` and `1e400`.
- `parse_qwen_tool_calls` with `tools=None` and a recovered call raises `TypeError` in Python while it builds the schemas; Rust treats it as a validation failure: `<tool_call><function=f><parameter=a>one</parameter></function><tool_call><function=f><parameter=a>two</parameter></function></tool_call>` at `finish_reason="stop"` raises in Python and gives `("", [f {"a": "two"}], ("malformed",))` in Rust.
