// SPDX-License-Identifier: Apache-2.0
//! The wire types serialize to messages the committed JSON Schema accepts.

use omlx_ewp::SCHEMA_JSON;
use omlx_ewp::types::{
    EmbeddingsRequest, EmbeddingsResponse, ErrorBody, ErrorInfo, EvictRequest, EvictResponse,
    GenerationRequest, Hello, Input, Loading, Memory, ModelRow, Out, PrepareRequest,
    PrepareResponse, Queued, RerankRequest, RerankResponse, Sampling,
};
use serde::Serialize;
use serde_json::{Value, json};

fn errors(definition: &str, instance: &Value) -> Vec<String> {
    let mut schema: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
    assert!(
        schema["$defs"].get(definition).is_some(),
        "no $defs/{definition}"
    );
    schema["$ref"] = json!(format!("#/$defs/{definition}"));
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator
        .iter_errors(instance)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect()
}

fn assert_valid<T: Serialize>(definition: &str, value: &T) {
    let instance = serde_json::to_value(value).unwrap();
    assert_eq!(errors(definition, &instance), Vec::<String>::new());
}

fn chat() -> Input {
    Input::Chat {
        messages: vec![json!({"role": "user", "content": "hello world"})],
        tools: None,
        chat_template_kwargs: None,
    }
}

fn out(finished: bool, finish_reason: Option<&str>) -> Out {
    Out {
        new_text: "t0".to_owned(),
        finished,
        finish_reason: finish_reason.map(str::to_owned),
        prompt_tokens: 2,
        completion_tokens: 1,
        cached_tokens: 0,
        tool_calls: None,
        new_token_ids: Some(vec![0]),
    }
}

#[test]
fn schema_is_a_valid_draft_2020_12_document() {
    let schema: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert!(jsonschema::meta::is_valid(&schema));
    assert_eq!(schema["$defs"].as_object().unwrap().len(), 21);
}

#[test]
fn every_wire_type_matches_its_definition() {
    assert_valid(
        "Hello",
        &Hello {
            ewp: 1,
            host: "fake".to_owned(),
            pid: 7,
            mlx: "0.0.0".to_owned(),
            families: vec!["fake".to_owned()],
            capabilities: vec!["generations".to_owned()],
        },
    );
    assert_valid(
        "GenerationRequest",
        &GenerationRequest {
            id: "g-1".to_owned(),
            model: "m".to_owned(),
            input: chat(),
            sampling: Sampling {
                max_tokens: Some(4),
                temperature: Some(0.0),
                stop: Some(vec!["x".to_owned()]),
                ..Sampling::default()
            },
        },
    );
    assert_valid(
        "GenerationRequest",
        &GenerationRequest {
            id: "g-2".to_owned(),
            model: "m".to_owned(),
            input: Input::Completion {
                prompt: "hello".to_owned(),
            },
            sampling: Sampling::default(),
        },
    );
    assert_valid(
        "Queued",
        &Queued {
            id: "g-1".to_owned(),
            model: "m".to_owned(),
        },
    );
    assert_valid(
        "Loading",
        &Loading {
            model: "m".to_owned(),
        },
    );
    assert_valid("Out", &out(false, None));
    assert_valid("Out", &out(true, Some("length")));
    let error = ErrorInfo {
        code: "model_not_found".to_owned(),
        message: "Model 'x' not found".to_owned(),
    };
    assert_valid("ErrorInfo", &error);
    assert_valid("ErrorBody", &ErrorBody { error });
    assert_valid(
        "PrepareRequest",
        &PrepareRequest {
            model: "m".to_owned(),
            input: chat(),
        },
    );
    assert_valid(
        "PrepareResponse",
        &PrepareResponse {
            prompt: "hello world".to_owned(),
            prompt_tokens: 2,
            token_ids: vec![0, 1],
        },
    );
    let row = ModelRow {
        id: "m".to_owned(),
        loaded: true,
        loading: false,
        pinned: false,
        estimated_bytes: 1000,
        resident_bytes: 1000,
        leases: 0,
        active: 0,
    };
    assert_valid("ModelRow", &row);
    assert_valid(
        "Memory",
        &Memory {
            resident_bytes: 1000,
            reserved_bytes: 0,
            models: vec![row],
        },
    );
    assert_valid("EvictRequest", &EvictRequest { abort_active: true });
    assert_valid(
        "EvictResponse",
        &EvictResponse {
            id: "m".to_owned(),
            evicted: true,
        },
    );
    assert_valid(
        "EmbeddingsRequest",
        &EmbeddingsRequest {
            model: "e".to_owned(),
            input: vec!["a b".to_owned()],
        },
    );
    assert_valid(
        "EmbeddingsResponse",
        &EmbeddingsResponse {
            embeddings: vec![vec![3.0, 1.0]],
            total_tokens: 2,
            dimensions: 2,
        },
    );
    assert_valid(
        "RerankRequest",
        &RerankRequest {
            model: "r".to_owned(),
            query: "q".to_owned(),
            documents: vec!["a".to_owned()],
            top_n: Some(1),
        },
    );
    assert_valid(
        "RerankResponse",
        &RerankResponse {
            scores: vec![1.0],
            indices: vec![0],
            total_tokens: 1,
        },
    );
}

#[test]
fn schema_rejects_messages_that_break_the_protocol() {
    let unfinished_with_reason = json!({
        "new_text": "", "finished": false, "finish_reason": "stop",
        "prompt_tokens": 0, "completion_tokens": 0
    });
    assert_eq!(errors("Out", &unfinished_with_reason).len(), 1);
    let finished_without_reason = json!({
        "new_text": "", "finished": true, "finish_reason": null,
        "prompt_tokens": 0, "completion_tokens": 0
    });
    assert_eq!(errors("Out", &finished_without_reason).len(), 1);
    let bad_id = json!({
        "id": "has space", "model": "m",
        "input": {"type": "completion", "prompt": "x"}
    });
    assert_eq!(errors("GenerationRequest", &bad_id).len(), 1);
    let empty_chat = json!({
        "id": "g", "model": "m", "input": {"type": "chat", "messages": []}
    });
    assert!(!errors("GenerationRequest", &empty_chat).is_empty());
    let wrong_version = json!({
        "ewp": 2, "host": "x", "pid": 1, "mlx": "", "families": [], "capabilities": []
    });
    assert_eq!(errors("Hello", &wrong_version).len(), 1);
}

#[test]
fn schema_accepts_fields_added_later() {
    let future = json!({
        "id": "g", "model": "m", "input": {"type": "completion", "prompt": "x"},
        "priority": 3
    });
    assert_eq!(errors("GenerationRequest", &future), Vec::<String>::new());
    let parsed: GenerationRequest = serde_json::from_value(future).unwrap();
    assert_eq!(parsed.id, "g");
}
