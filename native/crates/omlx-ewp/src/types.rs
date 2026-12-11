// SPDX-License-Identifier: Apache-2.0
//! Wire types of the Engine Worker Protocol v1.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Protocol major version carried in `hello.ewp`.
pub const EWP_VERSION: u32 = 1;
/// Path prefix of every EWP v1 route.
pub const EWP_PREFIX: &str = "/_engine/v1";

/// Answer of `GET /hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub ewp: u32,
    pub host: String,
    pub pid: u32,
    pub mlx: String,
    pub families: Vec<String>,
    pub capabilities: Vec<String>,
}

/// What a generation or a prepare call runs on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    Chat {
        messages: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tools: Option<Vec<Value>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat_template_kwargs: Option<Map<String, Value>>,
    },
    Completion {
        prompt: String,
    },
}

/// Sampling options; an absent field takes the host default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sampling {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Body of `POST /generations`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerationRequest {
    pub id: String,
    pub model: String,
    pub input: Input,
    #[serde(default)]
    pub sampling: Sampling,
}

/// Data of the `queued` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub id: String,
    pub model: String,
}

/// Data of the `loading` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loading {
    pub model: String,
}

/// Data of the `out` event: one output delta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Out {
    pub new_text: String,
    pub finished: bool,
    pub finish_reason: Option<String>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub tool_calls: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_token_ids: Option<Vec<u32>>,
}

/// Data of the `error` event and the `error` member of an error body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
}

/// Body of every non-2xx answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorInfo,
}

/// One event of a generation stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Queued(Queued),
    Loading(Loading),
    Out(Out),
    Error(ErrorInfo),
}

impl Event {
    /// The SSE event name.
    pub fn name(&self) -> &'static str {
        match self {
            Event::Queued(_) => "queued",
            Event::Loading(_) => "loading",
            Event::Out(_) => "out",
            Event::Error(_) => "error",
        }
    }

    /// True for the one event that ends a stream.
    pub fn is_terminal(&self) -> bool {
        match self {
            Event::Out(out) => out.finished,
            Event::Error(_) => true,
            Event::Queued(_) | Event::Loading(_) => false,
        }
    }

    /// Decode an SSE event; `Ok(None)` for an event name this version does not know.
    pub fn decode(name: &str, data: &str) -> Result<Option<Event>, serde_json::Error> {
        Ok(Some(match name {
            "queued" => Event::Queued(serde_json::from_str(data)?),
            "loading" => Event::Loading(serde_json::from_str(data)?),
            "out" => Event::Out(serde_json::from_str(data)?),
            "error" => Event::Error(serde_json::from_str(data)?),
            _ => return Ok(None),
        }))
    }

    /// The JSON text of the event data.
    pub fn data(&self) -> Result<String, serde_json::Error> {
        match self {
            Event::Queued(data) => serde_json::to_string(data),
            Event::Loading(data) => serde_json::to_string(data),
            Event::Out(data) => serde_json::to_string(data),
            Event::Error(data) => serde_json::to_string(data),
        }
    }
}

/// Body of `POST /prepare`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareRequest {
    pub model: String,
    pub input: Input,
}

/// Answer of `POST /prepare`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareResponse {
    pub prompt: String,
    pub prompt_tokens: u64,
    pub token_ids: Vec<u32>,
}

/// One model row of `GET /memory`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub loaded: bool,
    pub loading: bool,
    pub pinned: bool,
    pub estimated_bytes: u64,
    pub resident_bytes: u64,
    pub leases: u32,
    pub active: u32,
}

/// Answer of `GET /memory`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub resident_bytes: u64,
    pub reserved_bytes: u64,
    pub models: Vec<ModelRow>,
}

/// Body of `POST /models/{id}/evict`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EvictRequest {
    #[serde(default)]
    pub abort_active: bool,
}

/// Answer of `POST /models/{id}/evict`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvictResponse {
    pub id: String,
    pub evicted: bool,
}

/// Body of `POST /embeddings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingsRequest {
    pub model: String,
    pub input: Vec<String>,
}

/// Answer of `POST /embeddings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingsResponse {
    pub embeddings: Vec<Vec<f64>>,
    pub total_tokens: u64,
    pub dimensions: u32,
}

/// Body of `POST /rerank`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RerankRequest {
    pub model: String,
    pub query: String,
    pub documents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_n: Option<u32>,
}

/// Answer of `POST /rerank`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RerankResponse {
    pub scores: Vec<f64>,
    pub indices: Vec<u32>,
    pub total_tokens: u64,
}
