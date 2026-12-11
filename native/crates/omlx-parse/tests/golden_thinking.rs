// SPDX-License-Identifier: Apache-2.0
mod common;

use common::{arg, arg_str, check_records, read_jsonl};
use omlx_parse::thinking::{
    ExtractOptions, ThinkingParser, ThinkingTokenizer, TokenizerFacts, extract_thinking,
    final_turn_start, leading_thinking_only, normalize_think_tags, prompt_opens_thinking,
};
use serde_json::{Value, json};

fn ids(v: &Value) -> Vec<i64> {
    v.as_array()
        .expect("token ids are a list")
        .iter()
        .map(|x| x.as_i64().expect("token id is an int"))
        .collect()
}

fn facts(v: &Value) -> Option<TokenizerFacts> {
    if v.is_null() {
        return None;
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Some(TokenizerFacts {
        think_start: text("think_start"),
        think_end: text("think_end"),
        name_or_path: text("name_or_path"),
        think_start_id: v["think_start_id"].as_i64(),
        think_end_id: v["think_end_id"].as_i64(),
        token_ids: v["token_ids"]
            .as_object()
            .expect("token_ids object")
            .iter()
            .map(|(k, x)| (k.clone(), x.as_i64()))
            .collect(),
        encodings: v["encodings"]
            .as_array()
            .expect("encodings list")
            .iter()
            .map(|pair| {
                let text = pair[0].as_str().expect("encoded text").to_string();
                (text, (!pair[1].is_null()).then(|| ids(&pair[1])))
            })
            .collect(),
    })
}

fn flag(rec: &Value, name: &str) -> bool {
    arg(rec, name).as_bool().unwrap_or(false)
}

#[test]
fn normalize_think_tags_goldens() {
    check_records("thinking/normalize_think_tags.jsonl", 4, |rec| {
        Ok(json!(normalize_think_tags(arg_str(rec, "text"))))
    });
}

#[test]
fn extract_thinking_goldens() {
    check_records("thinking/extract_thinking.jsonl", 83, |rec| {
        let opts = ExtractOptions {
            truncated: flag(rec, "truncated"),
            start_in_thinking: flag(rec, "start_in_thinking"),
            leading_only: flag(rec, "leading_only"),
        };
        let (thinking, content) = extract_thinking(arg_str(rec, "text"), opts);
        Ok(json!([thinking, content]))
    });
}

#[test]
fn final_turn_start_goldens() {
    check_records("thinking/final_turn_start.jsonl", 8, |rec| {
        let tok = facts(arg(rec, "tokenizer")).expect("a tokenizer");
        Ok(json!(final_turn_start(
            &tok,
            &ids(arg(rec, "prompt_token_ids"))
        )))
    });
}

#[test]
fn leading_thinking_only_goldens() {
    check_records("thinking/leading_thinking_only.jsonl", 3, |rec| {
        let tok = facts(arg(rec, "tokenizer"));
        Ok(json!(leading_thinking_only(
            tok.as_ref().map(|t| t as &dyn ThinkingTokenizer)
        )))
    });
}

#[test]
fn prompt_opens_thinking_goldens() {
    check_records("thinking/prompt_opens_thinking.jsonl", 9, |rec| {
        let tok = facts(arg(rec, "tokenizer"));
        let prompt_ids = rec["args"].get("prompt_token_ids").map(ids);
        let (opens, tag) = prompt_opens_thinking(
            tok.as_ref().map(|t| t as &dyn ThinkingTokenizer),
            arg_str(rec, "prompt"),
            prompt_ids.as_deref(),
        );
        Ok(json!([opens, tag]))
    });
}

fn replay_parser(rel: &str, expected_len: usize) {
    let records = read_jsonl(rel);
    assert_eq!(records.len(), expected_len, "{rel} record count");
    let mut failures = Vec::new();
    for (n, rec) in records.iter().enumerate() {
        let start = rec["start_in_thinking"]
            .as_bool()
            .expect("start_in_thinking");
        let leading = rec["leading_only"].as_bool().expect("leading_only");
        let mut parser = ThinkingParser::new(start, leading);
        for (k, op) in rec["ops"].as_array().expect("ops").iter().enumerate() {
            let (thinking, content) = match op["op"].as_str() {
                Some("feed") => parser.feed(op["text"].as_str().expect("feed text")),
                Some("finish") => parser.finish(
                    op["truncated"].as_bool().expect("truncated"),
                    op["has_tool_calls"].as_bool().expect("has_tool_calls"),
                ),
                other => panic!("{rel}#{n}: unknown op {other:?}"),
            };
            if json!([thinking, content]) != op["out"] {
                failures.push(format!(
                    "{rel}#{n} op {k}: expected {} got [{thinking:?}, {content:?}]",
                    op["out"]
                ));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} sessions differ:\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
}

#[test]
fn parser_session_goldens() {
    replay_parser("thinking/parser_sessions.jsonl", 28);
}

#[test]
fn parser_chunking_goldens() {
    replay_parser("thinking/parser_chunkings.jsonl", 2016);
}

#[test]
fn python_whitespace_around_leading_think() {
    let opts = ExtractOptions {
        leading_only: true,
        ..ExtractOptions::default()
    };
    assert_eq!(
        extract_thinking(
            "\u{1c}\u{3000}<think> plan \u{1f}</think>\u{1d}answer\u{85}",
            opts
        ),
        ("plan".to_string(), "answer".to_string())
    );
    let mut parser = ThinkingParser::new(false, true);
    assert_eq!(
        parser.feed("\u{1c}<think>a</think>b"),
        ("a".to_string(), "\u{1c}b".to_string())
    );
}

#[test]
fn cjk_chunks_split_around_partial_tags() {
    let mut parser = ThinkingParser::new(false, false);
    assert_eq!(parser.feed("思考<thi"), (String::new(), "思考".to_string()));
    assert_eq!(
        parser.feed("nk>推理</th"),
        ("推理".to_string(), String::new())
    );
    assert_eq!(parser.feed("ink>答"), (String::new(), "答".to_string()));
    assert_eq!(parser.finish(false, false), (String::new(), String::new()));
}
