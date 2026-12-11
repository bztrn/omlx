// SPDX-License-Identifier: Apache-2.0
//! A deterministic EWP host without a model, for tests and `omlx-conform ewp-fake`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

use crate::server::{error_response, event_frame, event_stream_response};
use crate::types::{
    EWP_PREFIX, EWP_VERSION, EmbeddingsRequest, EmbeddingsResponse, ErrorInfo, Event, EvictRequest,
    EvictResponse, GenerationRequest, Hello, Input, Loading, Memory, ModelRow, Out, PrepareRequest,
    PrepareResponse, Queued, RerankRequest, RerankResponse,
};

/// The generation model of the fake host.
pub const FAKE_LLM: &str = "fake-llm";
/// The embedding model of the fake host.
pub const FAKE_EMBED: &str = "fake-embed";
/// The rerank model of the fake host.
pub const FAKE_RERANK: &str = "fake-rerank";

const DEFAULT_MAX_TOKENS: u32 = 16;
const MODEL_BYTES: u64 = 1000;
/// Pause before each token, so that a client can act while a generation runs.
const TOKEN_INTERVAL: Duration = Duration::from_millis(2);
/// Tokens after which a generation of [`Fault::StopEarly`] ends.
pub const STOP_EARLY_TOKENS: u64 = 48;

/// A protocol violation the fake host commits on purpose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fault {
    /// Follow the protocol.
    #[default]
    None,
    /// End a generation that reaches `max_tokens` without its terminal event.
    NoTerminal,
    /// Keep generating to the end after the client closed the stream.
    IgnoreDisconnect,
    /// Send `new_token_ids: null` in every `out` event, which the schema forbids.
    NullTokenIds,
    /// End every generation after [`STOP_EARLY_TOKENS`] tokens with finish_reason `stop`,
    /// as a model does that reaches its end-of-sequence token.
    StopEarly,
}

#[derive(Debug, Default)]
struct Inner {
    loaded: bool,
    live: HashSet<String>,
    abort_requested: HashSet<String>,
}

#[derive(Debug)]
struct Shared {
    fault: Fault,
    inner: Mutex<Inner>,
    dropped: watch::Sender<Vec<String>>,
}

impl Shared {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The fake host. Clones share one state.
#[derive(Debug, Clone)]
pub struct FakeHost {
    shared: Arc<Shared>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHost {
    /// A host that follows the protocol.
    pub fn new() -> Self {
        Self::with_fault(Fault::None)
    }

    /// A host that commits `fault`.
    pub fn with_fault(fault: Fault) -> Self {
        Self {
            shared: Arc::new(Shared {
                fault,
                inner: Mutex::new(Inner::default()),
                dropped: watch::Sender::new(Vec::new()),
            }),
        }
    }

    /// The routes of the host, under `/_engine/v1`.
    pub fn router(&self) -> Router {
        let routes = Router::new()
            .route("/hello", get(hello))
            .route("/generations", post(generations))
            .route("/generations/{id}", delete(delete_generation))
            .route("/prepare", post(prepare))
            .route("/memory", get(memory))
            .route("/models/{id}/evict", post(evict))
            .route("/embeddings", post(embeddings))
            .route("/rerank", post(rerank))
            .route("/config/apply", post(config_apply))
            .with_state(self.shared.clone());
        Router::new().nest(EWP_PREFIX, routes)
    }

    /// Wait until the stream of generation `id` was dropped before its terminal event.
    pub async fn wait_dropped(&self, id: &str) {
        let mut dropped = self.shared.dropped.subscribe();
        // The sender lives in `self`, so the channel cannot close while we wait.
        let _ = dropped
            .wait_for(|ids| ids.iter().any(|seen| seen == id))
            .await;
    }
}

fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|error| {
        error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &error.to_string(),
        )
    })
}

fn invalid(message: &str) -> Response {
    error_response(StatusCode::BAD_REQUEST, "invalid_request", message)
}

fn word_count(input: &Input) -> u64 {
    let count = |text: &str| text.split_whitespace().count() as u64;
    match input {
        Input::Chat { messages, .. } => messages
            .iter()
            .filter_map(|message| message.get("content").and_then(Value::as_str))
            .map(count)
            .sum(),
        Input::Completion { prompt } => count(prompt),
    }
}

async fn hello() -> Json<Hello> {
    Json(Hello {
        ewp: EWP_VERSION,
        host: "fake".to_owned(),
        pid: std::process::id(),
        mlx: "0.0.0".to_owned(),
        families: vec!["fake".to_owned()],
        capabilities: [
            "generations",
            "prepare",
            "memory",
            "evict",
            "embeddings",
            "rerank",
        ]
        .map(str::to_owned)
        .to_vec(),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Queued,
    Loading,
    Tokens,
    Failed(&'static str),
    Done,
}

struct Run {
    shared: Arc<Shared>,
    request: GenerationRequest,
    prompt_tokens: u64,
    max_tokens: u64,
    produced: u64,
    phase: Phase,
}

impl Run {
    fn step(&mut self) -> Option<Event> {
        let model = self.request.model.clone();
        match self.phase {
            Phase::Queued => {
                self.phase = match model.as_str() {
                    FAKE_LLM if self.shared.inner().loaded => Phase::Tokens,
                    FAKE_LLM => Phase::Loading,
                    FAKE_EMBED | FAKE_RERANK => Phase::Failed("invalid_request"),
                    _ => Phase::Failed("model_not_found"),
                };
                Some(Event::Queued(Queued {
                    id: self.request.id.clone(),
                    model,
                }))
            }
            Phase::Loading => {
                self.shared.inner().loaded = true;
                self.phase = Phase::Tokens;
                Some(Event::Loading(Loading { model }))
            }
            Phase::Failed(code) => {
                self.phase = Phase::Done;
                Some(Event::Error(ErrorInfo {
                    code: code.to_owned(),
                    message: format!("Model '{model}' cannot generate"),
                }))
            }
            Phase::Tokens => Some(Event::Out(self.token()?)),
            Phase::Done => None,
        }
    }

    fn token(&mut self) -> Option<Out> {
        let aborted = self
            .shared
            .inner()
            .abort_requested
            .contains(&self.request.id);
        let mut out = Out {
            new_text: String::new(),
            finished: true,
            finish_reason: Some("abort".to_owned()),
            prompt_tokens: self.prompt_tokens,
            completion_tokens: self.produced,
            cached_tokens: 0,
            tool_calls: None,
            new_token_ids: None,
        };
        if !aborted {
            let separator = if self.produced == 0 { "" } else { " " };
            out.new_text = format!("{separator}t{}", self.produced);
            out.new_token_ids = Some(vec![self.produced as u32]);
            self.produced += 1;
            out.completion_tokens = self.produced;
            out.finished = self.produced == self.max_tokens;
            out.finish_reason = out.finished.then(|| "length".to_owned());
            if self.shared.fault == Fault::StopEarly && self.produced == STOP_EARLY_TOKENS {
                out.finished = true;
                out.finish_reason = Some("stop".to_owned());
            }
        }
        if out.finished {
            self.phase = Phase::Done;
            if !aborted && self.shared.fault == Fault::NoTerminal {
                return None;
            }
        }
        Some(out)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let mut inner = self.shared.inner();
        inner.live.remove(&self.request.id);
        inner.abort_requested.remove(&self.request.id);
        drop(inner);
        if self.phase != Phase::Done {
            self.shared
                .dropped
                .send_modify(|ids| ids.push(self.request.id.clone()));
        }
    }
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

async fn generations(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let request: GenerationRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if !valid_id(&request.id) {
        return invalid("id: must match ^[A-Za-z0-9._:-]{1,128}$");
    }
    if matches!(&request.input, Input::Chat { messages, .. } if messages.is_empty()) {
        return invalid("input.messages: must not be empty");
    }
    let max_tokens = request.sampling.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    if max_tokens == 0 {
        return invalid("sampling.max_tokens: must be at least 1");
    }
    if !shared.inner().live.insert(request.id.clone()) {
        return error_response(
            StatusCode::CONFLICT,
            "duplicate_generation",
            &format!("generation '{}' is still running", request.id),
        );
    }
    let fault = shared.fault;
    let run = Run {
        prompt_tokens: word_count(&request.input),
        max_tokens: u64::from(max_tokens),
        produced: 0,
        phase: Phase::Queued,
        shared,
        request,
    };
    let frames = stream::unfold(run, |mut run| async move {
        if run.phase == Phase::Tokens {
            tokio::time::sleep(TOKEN_INTERVAL).await;
        }
        let event = run.step()?;
        let frame = if run.shared.fault == Fault::NullTokenIds {
            null_token_ids_frame(&event)
        } else {
            event_frame(&event)
        };
        Some((frame.ok()?, run))
    });
    if fault != Fault::IgnoreDisconnect {
        return event_stream_response(frames);
    }
    let (sender, mut receiver) = mpsc::channel::<Bytes>(1);
    tokio::spawn(async move {
        let mut frames = std::pin::pin!(frames);
        while let Some(frame) = frames.next().await {
            // A closed receiver is ignored: this fault keeps generating regardless.
            let _ = sender.send(frame).await;
        }
    });
    event_stream_response(stream::poll_fn(move |context| receiver.poll_recv(context)))
}

fn null_token_ids_frame(event: &Event) -> Result<Bytes, serde_json::Error> {
    let Event::Out(out) = event else {
        return event_frame(event);
    };
    let mut data = serde_json::to_value(out)?;
    if let Value::Object(members) = &mut data {
        members.insert("new_token_ids".to_owned(), Value::Null);
    }
    Ok(Bytes::from(format!("event: out\ndata: {data}\n\n")))
}

async fn delete_generation(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
) -> StatusCode {
    let mut inner = shared.inner();
    if inner.live.contains(&id) {
        inner.abort_requested.insert(id);
    }
    StatusCode::NO_CONTENT
}

async fn prepare(body: Bytes) -> Response {
    let request: PrepareRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_LLM {
        return error_response(
            StatusCode::NOT_FOUND,
            "model_not_found",
            &format!("Model '{}' not found", request.model),
        );
    }
    let Input::Chat { messages, .. } = &request.input else {
        return invalid("input.type: must be chat");
    };
    let prompt = messages
        .iter()
        .filter_map(|message| message.get("content").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let prompt_tokens = word_count(&request.input);
    Json(PrepareResponse {
        prompt,
        prompt_tokens,
        token_ids: (0..prompt_tokens as u32).collect(),
    })
    .into_response()
}

async fn memory(State(shared): State<Arc<Shared>>) -> Json<Memory> {
    let inner = shared.inner();
    let active = inner.live.len() as u32;
    let row = |id: &str, loaded: bool, active: u32| ModelRow {
        id: id.to_owned(),
        loaded,
        loading: false,
        pinned: false,
        estimated_bytes: MODEL_BYTES,
        resident_bytes: if loaded { MODEL_BYTES } else { 0 },
        leases: active,
        active,
    };
    Json(Memory {
        resident_bytes: if inner.loaded { MODEL_BYTES } else { 0 },
        reserved_bytes: 0,
        models: vec![
            row(FAKE_EMBED, false, 0),
            row(FAKE_LLM, inner.loaded, active),
            row(FAKE_RERANK, false, 0),
        ],
    })
}

async fn evict(State(shared): State<Arc<Shared>>, Path(id): Path<String>, body: Bytes) -> Response {
    let body = if body.is_empty() {
        Bytes::from_static(b"{}")
    } else {
        body
    };
    if let Err(response) = parse::<EvictRequest>(&body) {
        return response;
    }
    if ![FAKE_LLM, FAKE_EMBED, FAKE_RERANK].contains(&id.as_str()) {
        return error_response(
            StatusCode::NOT_FOUND,
            "model_not_found",
            &format!("Model '{id}' not found"),
        );
    }
    let mut inner = shared.inner();
    let evicted = inner.live.is_empty() || id != FAKE_LLM;
    if evicted && id == FAKE_LLM {
        inner.loaded = false;
    }
    Json(EvictResponse { id, evicted }).into_response()
}

async fn embeddings(body: Bytes) -> Response {
    let request: EmbeddingsRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_EMBED {
        return invalid(&format!(
            "Model '{}' is not an embedding model",
            request.model
        ));
    }
    let embeddings = request
        .input
        .iter()
        .map(|text| vec![text.len() as f64, 1.0])
        .collect();
    let total_tokens = request
        .input
        .iter()
        .map(|text| text.split_whitespace().count() as u64)
        .sum();
    Json(EmbeddingsResponse {
        embeddings,
        total_tokens,
        dimensions: 2,
    })
    .into_response()
}

async fn rerank(body: Bytes) -> Response {
    let request: RerankRequest = match parse(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.model != FAKE_RERANK {
        return invalid(&format!(
            "Model '{}' is not a reranker model",
            request.model
        ));
    }
    let count = request.documents.len() as u32;
    let kept = request.top_n.map_or(count, |top_n| top_n.min(count));
    Json(RerankResponse {
        scores: (0..count).map(|rank| 1.0 / f64::from(rank + 1)).collect(),
        indices: (0..kept).collect(),
        total_tokens: request
            .documents
            .iter()
            .map(|text| text.split_whitespace().count() as u64)
            .sum(),
    })
    .into_response()
}

async fn config_apply() -> Response {
    error_response(
        StatusCode::NOT_IMPLEMENTED,
        "unsupported",
        "config/apply is not implemented by this host",
    )
}
