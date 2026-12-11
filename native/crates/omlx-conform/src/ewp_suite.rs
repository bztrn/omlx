// SPDX-License-Identifier: Apache-2.0
//! The EWP v1 conformance suite: every host has to pass it.

use std::future::Future;
use std::time::Duration;

use http::{Method, StatusCode};
use omlx_ewp::SCHEMA_JSON;
use omlx_ewp::client::{EwpClient, EwpError};
use omlx_ewp::types::{
    EmbeddingsRequest, ErrorBody, Event, EvictRequest, GenerationRequest, Input, ModelRow, Out,
    PrepareRequest, RerankRequest, Sampling,
};
use serde_json::{Value, json};

const LONG: u32 = 1024;
const POLL: Duration = Duration::from_millis(20);
const SETTLE: Duration = Duration::from_secs(10);
const CALIBRATION_TOKENS: u32 = 64;
const MAX_DROP_TOKENS: u32 = 1_000_000;
const DROP_AFTER: usize = 3;
const UNKNOWN_MODEL: &str = "ewp-conformance-no-such-model";

/// What the suite runs against.
#[derive(Debug, Clone)]
pub struct SuiteOptions {
    pub model: String,
    pub embedding_model: Option<String>,
    pub rerank_model: Option<String>,
}

/// How one check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Skip(String),
    Fail(String),
}

/// One check with its verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: &'static str,
    pub verdict: Verdict,
}

impl CheckResult {
    /// The report line: `ok name`, `skip name: reason` or `FAIL name: detail`.
    pub fn line(&self) -> String {
        match &self.verdict {
            Verdict::Pass => format!("ok {}", self.name),
            Verdict::Skip(reason) => format!("skip {}: {reason}", self.name),
            Verdict::Fail(detail) => format!("FAIL {}: {detail}", self.name),
        }
    }
}

type Check = Result<Verdict, String>;

fn text(error: EwpError) -> String {
    error.to_string()
}

fn ensure(condition: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message()) }
}

fn validate(definition: &str, instance: &Value) -> Result<(), String> {
    let mut schema: Value = serde_json::from_str(SCHEMA_JSON).map_err(|e| e.to_string())?;
    schema["$ref"] = json!(format!("#/$defs/{definition}"));
    let validator = jsonschema::validator_for(&schema).map_err(|e| e.to_string())?;
    let errors: Vec<String> = validator
        .iter_errors(instance)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect();
    ensure(errors.is_empty(), || {
        format!("{definition} schema: {}", errors.join("; "))
    })
}

struct Suite<'a> {
    client: &'a EwpClient,
    options: &'a SuiteOptions,
    run: u32,
}

/// The events of a finished generation, checked against the ordering rules.
struct Finished {
    loading: usize,
    text: String,
    last: Out,
}

impl Suite<'_> {
    fn request(&self, name: &str, model: &str, max_tokens: u32) -> GenerationRequest {
        GenerationRequest {
            id: format!("conf-{}-{name}", self.run),
            model: model.to_owned(),
            input: Input::Chat {
                messages: vec![json!({"role": "user", "content": "hello world"})],
                tools: None,
                chat_template_kwargs: None,
            },
            sampling: Sampling {
                max_tokens: Some(max_tokens),
                temperature: Some(0.0),
                ..Sampling::default()
            },
        }
    }

    async fn events(&self, request: &GenerationRequest) -> Result<Vec<(Event, String)>, String> {
        let mut stream = self.client.generate(request).await.map_err(text)?;
        let mut events = Vec::new();
        while let Some(event) = stream.next_with_data().await.map_err(text)? {
            events.push(event);
        }
        Ok(events)
    }

    async fn finished(&self, request: &GenerationRequest) -> Result<Finished, String> {
        let (events, raw): (Vec<Event>, Vec<String>) =
            self.events(request).await?.into_iter().unzip();
        let names: Vec<&str> = events.iter().map(Event::name).collect();
        for (event, raw) in events.iter().zip(&raw) {
            let data: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            let definition = match event {
                Event::Queued(_) => "Queued",
                Event::Loading(_) => "Loading",
                Event::Out(_) => "Out",
                Event::Error(_) => "ErrorInfo",
            };
            validate(definition, &data)?;
        }
        match events.first() {
            Some(Event::Queued(queued)) => ensure(
                queued.id == request.id && queued.model == request.model,
                || format!("queued carries {queued:?}"),
            )?,
            _ => return Err(format!("first event is not queued: {names:?}")),
        }
        let loading = names.iter().filter(|name| **name == "loading").count();
        let first_out = names.iter().position(|name| *name == "out");
        let last_loading = names.iter().rposition(|name| *name == "loading");
        ensure(loading <= 1, || format!("{loading} loading events"))?;
        ensure(
            names.iter().filter(|name| **name == "queued").count() == 1,
            || format!("queued repeated: {names:?}"),
        )?;
        if let (Some(out), Some(loading)) = (first_out, last_loading) {
            ensure(loading < out, || format!("loading after out: {names:?}"))?;
        }
        let outs: Vec<&Out> = events
            .iter()
            .filter_map(|event| match event {
                Event::Out(out) => Some(out),
                _ => None,
            })
            .collect();
        let Some(Event::Out(last)) = events.last() else {
            return Err(format!("the stream does not end with out: {names:?}"));
        };
        ensure(
            outs.windows(2)
                .all(|pair| pair[0].completion_tokens <= pair[1].completion_tokens),
            || "completion_tokens decreased".to_owned(),
        )?;
        Ok(Finished {
            loading,
            text: outs.iter().map(|out| out.new_text.as_str()).collect(),
            last: last.clone(),
        })
    }

    async fn row(&self, model: &str) -> Result<ModelRow, String> {
        let memory = self.client.memory().await.map_err(text)?;
        memory
            .models
            .into_iter()
            .find(|row| row.id == model)
            .ok_or_else(|| format!("memory has no row for '{model}'"))
    }

    /// Poll `/memory` until `settled` holds; EWP has no event for it.
    async fn settle(&self, what: &str, settled: impl Fn(&ModelRow) -> bool) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + SETTLE;
        loop {
            let row = self.row(&self.options.model).await?;
            if settled(&row) {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!("{what} not reached within {SETTLE:?}: {row:?}"));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn hello(&self) -> Check {
        let (status, body) = self
            .client
            .raw(Method::GET, "/hello", None)
            .await
            .map_err(text)?;
        ensure(status == StatusCode::OK, || format!("status {status}"))?;
        let hello: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("Hello", &hello)?;
        let capabilities = hello["capabilities"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        ensure(capabilities.contains(&json!("generations")), || {
            "capabilities lack 'generations'".to_owned()
        })?;
        Ok(Verdict::Pass)
    }

    async fn memory_shape(&self) -> Check {
        let (status, body) = self
            .client
            .raw(Method::GET, "/memory", None)
            .await
            .map_err(text)?;
        ensure(status == StatusCode::OK, || format!("status {status}"))?;
        let memory: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("Memory", &memory)?;
        self.row(&self.options.model).await?;
        Ok(Verdict::Pass)
    }

    async fn generation_greedy(&self) -> Check {
        let request = self.request("greedy", &self.options.model, 8);
        let finished = self.finished(&request).await?;
        let last = &finished.last;
        ensure(
            matches!(last.finish_reason.as_deref(), Some("length" | "stop")),
            || format!("finish_reason {:?}", last.finish_reason),
        )?;
        ensure((1..=8).contains(&last.completion_tokens), || {
            format!("completion_tokens {}", last.completion_tokens)
        })?;
        ensure(last.prompt_tokens >= 1, || "prompt_tokens is 0".to_owned())?;
        ensure(!finished.text.is_empty(), || "no text".to_owned())?;
        Ok(Verdict::Pass)
    }

    async fn generation_deterministic(&self) -> Check {
        let first = self
            .finished(&self.request("det-a", &self.options.model, 8))
            .await?;
        let second = self
            .finished(&self.request("det-b", &self.options.model, 8))
            .await?;
        ensure(first.text == second.text, || {
            format!("texts differ: {:?} vs {:?}", first.text, second.text)
        })?;
        ensure(
            first.last.completion_tokens == second.last.completion_tokens
                && first.last.finish_reason == second.last.finish_reason,
            || "usage or finish reason differ".to_owned(),
        )?;
        Ok(Verdict::Pass)
    }

    async fn completion_input(&self) -> Check {
        let mut request = self.request("completion", &self.options.model, 4);
        request.input = Input::Completion {
            prompt: "hello world".to_owned(),
        };
        let finished = self.finished(&request).await?;
        ensure((1..=4).contains(&finished.last.completion_tokens), || {
            format!("completion_tokens {}", finished.last.completion_tokens)
        })?;
        Ok(Verdict::Pass)
    }

    async fn unknown_model(&self) -> Check {
        let events: Vec<Event> = self
            .events(&self.request("unknown", UNKNOWN_MODEL, 4))
            .await?
            .into_iter()
            .map(|(event, _)| event)
            .collect();
        let names: Vec<&str> = events.iter().map(Event::name).collect();
        ensure(names == ["queued", "error"], || format!("events {names:?}"))?;
        match &events[1] {
            Event::Error(error) if error.code == "model_not_found" => Ok(Verdict::Pass),
            other => Err(format!("terminal {other:?}")),
        }
    }

    async fn refusal(&self, body: Vec<u8>) -> Result<(), String> {
        let (status, body) = self
            .client
            .raw(Method::POST, "/generations", Some(body))
            .await
            .map_err(text)?;
        ensure(status == StatusCode::BAD_REQUEST, || {
            format!("status {status}")
        })?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        validate("ErrorBody", &value)?;
        let parsed: ErrorBody = serde_json::from_value(value).map_err(|e| e.to_string())?;
        ensure(parsed.error.code == "invalid_request", || {
            format!("code {}", parsed.error.code)
        })
    }

    async fn invalid_request(&self) -> Check {
        self.refusal(b"{not json".to_vec()).await?;
        let mut spaced = self.request("x", &self.options.model, 1);
        spaced.id = "has space".to_owned();
        self.refusal(serde_json::to_vec(&spaced).map_err(|e| e.to_string())?)
            .await?;
        let mut empty = serde_json::to_value(self.request("empty", &self.options.model, 1))
            .map_err(|e| e.to_string())?;
        empty["input"]["messages"] = json!([]);
        self.refusal(empty.to_string().into_bytes()).await?;
        Ok(Verdict::Pass)
    }

    async fn duplicate_id(&self) -> Check {
        let request = self.request("dup", &self.options.model, LONG);
        let mut live = self.client.generate(&request).await.map_err(text)?;
        let first = live.next().await.map_err(text)?;
        ensure(matches!(first, Some(Event::Queued(_))), || {
            format!("first event {first:?}")
        })?;
        let verdict = match self.client.generate(&request).await {
            Err(EwpError::Status {
                status: 409, code, ..
            }) if code == "duplicate_generation" => Ok(Verdict::Pass),
            Err(other) => Err(other.to_string()),
            Ok(_) => Err("a second generation with a live id was accepted".to_owned()),
        };
        self.client
            .delete_generation(&request.id)
            .await
            .map_err(text)?;
        while live.next().await.map_err(text)?.is_some() {}
        verdict
    }

    async fn delete_aborts(&self) -> Check {
        self.client
            .delete_generation("conf-never-started")
            .await
            .map_err(text)?;
        let request = self.request("delete", &self.options.model, LONG);
        let mut stream = self.client.generate(&request).await.map_err(text)?;
        let mut deleted = false;
        let mut terminal = None;
        while let Some(event) = stream.next().await.map_err(text)? {
            match event {
                Event::Out(out) if out.finished => terminal = Some(out),
                Event::Out(_) if !deleted => {
                    deleted = true;
                    for _ in 0..2 {
                        self.client
                            .delete_generation(&request.id)
                            .await
                            .map_err(text)?;
                    }
                }
                Event::Error(error) => return Err(format!("error event {error:?}")),
                _ => {}
            }
        }
        let terminal = terminal.ok_or("no terminal out")?;
        ensure(terminal.finish_reason.as_deref() == Some("abort"), || {
            format!("finish_reason {:?}", terminal.finish_reason)
        })?;
        ensure(terminal.completion_tokens < u64::from(LONG), || {
            "the generation ran to its end".to_owned()
        })?;
        self.settle("idle after delete", |row| {
            row.active == 0 && row.leases == 0
        })
        .await?;
        Ok(Verdict::Pass)
    }

    async fn token_rate(&self) -> Result<Result<f64, String>, String> {
        let request = self.request("calibrate", &self.options.model, CALIBRATION_TOKENS);
        let mut stream = self.client.generate(&request).await.map_err(text)?;
        let mut first: Option<(tokio::time::Instant, u64)> = None;
        let mut last = None;
        while let Some(event) = stream.next().await.map_err(text)? {
            match event {
                Event::Out(out) => {
                    let now = tokio::time::Instant::now();
                    first.get_or_insert((now, out.completion_tokens));
                    last = Some((now, out));
                }
                Event::Error(error) => return Err(format!("error event {error:?}")),
                Event::Queued(_) | Event::Loading(_) => {}
            }
        }
        let (Some((start, from)), Some((end, terminal))) = (first, last) else {
            return Err("no output".to_owned());
        };
        let to = terminal.completion_tokens;
        // A model that stops by itself would also end the drop request within the settle window.
        if terminal.finish_reason.as_deref() != Some("length") || to < u64::from(CALIBRATION_TOKENS)
        {
            return Ok(Err(format!(
                "the calibration ended with finish_reason {:?} after {to} of {CALIBRATION_TOKENS} tokens",
                terminal.finish_reason
            )));
        }
        let tokens = to.saturating_sub(from);
        if tokens < 2 {
            return Ok(Err(format!("the calibration produced {to} tokens")));
        }
        Ok(Ok(tokens as f64 / (end - start).as_secs_f64()))
    }

    async fn drop_aborts(&self) -> Check {
        let rate = match self.token_rate().await? {
            Ok(rate) => rate,
            Err(reason) => return Ok(Verdict::Skip(reason)),
        };
        // Natural completion must take three settle windows, so that idling in one proves the abort.
        let needed = (rate * 3.0 * SETTLE.as_secs_f64()).ceil();
        if !needed.is_finite() || needed > f64::from(MAX_DROP_TOKENS) {
            return Ok(Verdict::Skip(format!(
                "at {rate:.0} tokens/s a generation of {MAX_DROP_TOKENS} tokens ends within {:?}",
                SETTLE * 3
            )));
        }
        let request = self.request("drop", &self.options.model, needed as u32);
        let mut stream = self.client.generate(&request).await.map_err(text)?;
        let mut outs = 0;
        while outs < DROP_AFTER {
            match stream.next().await.map_err(text)? {
                Some(Event::Out(out)) if !out.finished => outs += 1,
                Some(Event::Queued(_) | Event::Loading(_)) => {}
                other => return Err(format!("no output before the end: {other:?}")),
            }
        }
        drop(stream);
        self.settle("idle after drop", |row| row.active == 0 && row.leases == 0)
            .await?;
        let again = self
            .finished(&self.request("drop", &self.options.model, 2))
            .await?;
        ensure(again.last.completion_tokens >= 1, || {
            "the id of a dropped generation cannot be reused".to_owned()
        })?;
        Ok(Verdict::Pass)
    }

    async fn prepare(&self) -> Check {
        let request = self.request("prepare", &self.options.model, 1);
        let prepared = match self
            .client
            .prepare(&PrepareRequest {
                model: request.model.clone(),
                input: request.input.clone(),
            })
            .await
        {
            Ok(prepared) => prepared,
            Err(EwpError::Status { status: 501, .. }) => {
                return Ok(Verdict::Skip("the host answers 501".to_owned()));
            }
            Err(other) => return Err(other.to_string()),
        };
        ensure(!prepared.prompt.is_empty(), || "empty prompt".to_owned())?;
        ensure(
            prepared.prompt_tokens == prepared.token_ids.len() as u64,
            || "prompt_tokens differs from the number of token_ids".to_owned(),
        )?;
        let finished = self.finished(&request).await?;
        ensure(
            finished.last.prompt_tokens == prepared.prompt_tokens,
            || {
                format!(
                    "prepare counts {} prompt tokens, the generation {}",
                    prepared.prompt_tokens, finished.last.prompt_tokens
                )
            },
        )?;
        let missing = self
            .client
            .prepare(&PrepareRequest {
                model: UNKNOWN_MODEL.to_owned(),
                input: request.input,
            })
            .await;
        ensure(
            matches!(missing, Err(EwpError::Status { status: 404, .. })),
            || format!("unknown model: {missing:?}"),
        )?;
        Ok(Verdict::Pass)
    }

    async fn evict(&self) -> Check {
        let model = &self.options.model;
        self.finished(&self.request("evict-a", model, 1)).await?;
        self.settle("idle before evict", |row| {
            row.loaded && row.active == 0 && row.leases == 0
        })
        .await?;
        let answer = self
            .client
            .evict(model, &EvictRequest::default())
            .await
            .map_err(text)?;
        ensure(&answer.id == model, || format!("answer {answer:?}"))?;
        self.settle("unloaded after evict", |row| !row.loaded && !row.loading)
            .await?;
        let reloaded = self.finished(&self.request("evict-b", model, 1)).await?;
        ensure(reloaded.loading == 1, || {
            format!("{} loading events after an evict", reloaded.loading)
        })?;
        let missing = self
            .client
            .evict(UNKNOWN_MODEL, &EvictRequest::default())
            .await;
        ensure(
            matches!(missing, Err(EwpError::Status { status: 404, .. })),
            || format!("unknown model: {missing:?}"),
        )?;
        Ok(Verdict::Pass)
    }

    async fn embeddings(&self) -> Check {
        let Some(model) = &self.options.embedding_model else {
            return Ok(Verdict::Skip("no --embedding-model".to_owned()));
        };
        let answer = self
            .client
            .embeddings(&EmbeddingsRequest {
                model: model.clone(),
                input: vec!["hello world".to_owned(), "zulu".to_owned()],
            })
            .await
            .map_err(text)?;
        ensure(answer.embeddings.len() == 2, || {
            format!("{} vectors for 2 inputs", answer.embeddings.len())
        })?;
        ensure(
            answer.dimensions >= 1
                && answer
                    .embeddings
                    .iter()
                    .all(|vector| vector.len() == answer.dimensions as usize),
            || "vector lengths differ from dimensions".to_owned(),
        )?;
        Ok(Verdict::Pass)
    }

    async fn rerank(&self) -> Check {
        let Some(model) = &self.options.rerank_model else {
            return Ok(Verdict::Skip("no --rerank-model".to_owned()));
        };
        let answer = self
            .client
            .rerank(&RerankRequest {
                model: model.clone(),
                query: "hello".to_owned(),
                documents: vec![
                    "hello world".to_owned(),
                    "zulu".to_owned(),
                    "one two".to_owned(),
                ],
                top_n: Some(2),
            })
            .await
            .map_err(text)?;
        ensure(answer.scores.len() == 3, || {
            format!("{} scores for 3 documents", answer.scores.len())
        })?;
        ensure(
            answer.indices.len() == 2 && answer.indices.iter().all(|index| *index < 3),
            || format!("indices {:?}", answer.indices),
        )?;
        Ok(Verdict::Pass)
    }
}

async fn record(
    results: &mut Vec<CheckResult>,
    name: &'static str,
    check: impl Future<Output = Check>,
) {
    let verdict = check.await.unwrap_or_else(Verdict::Fail);
    results.push(CheckResult { name, verdict });
}

/// Run every check against the host behind `client`, in a fixed order.
pub async fn run(client: &EwpClient, options: &SuiteOptions) -> Vec<CheckResult> {
    let suite = Suite {
        client,
        options,
        run: std::process::id(),
    };
    let mut results = Vec::new();
    record(&mut results, "hello", suite.hello()).await;
    record(&mut results, "memory_shape", suite.memory_shape()).await;
    record(&mut results, "generation_greedy", suite.generation_greedy()).await;
    record(
        &mut results,
        "generation_deterministic",
        suite.generation_deterministic(),
    )
    .await;
    record(&mut results, "completion_input", suite.completion_input()).await;
    record(&mut results, "unknown_model", suite.unknown_model()).await;
    record(&mut results, "invalid_request", suite.invalid_request()).await;
    record(&mut results, "duplicate_id", suite.duplicate_id()).await;
    record(&mut results, "delete_aborts", suite.delete_aborts()).await;
    record(&mut results, "drop_aborts", suite.drop_aborts()).await;
    record(&mut results, "prepare", suite.prepare()).await;
    record(&mut results, "evict", suite.evict()).await;
    record(&mut results, "embeddings", suite.embeddings()).await;
    record(&mut results, "rerank", suite.rerank()).await;
    results
}

/// The last line of a report.
pub fn summary(results: &[CheckResult]) -> String {
    let count =
        |wanted: fn(&Verdict) -> bool| results.iter().filter(|r| wanted(&r.verdict)).count();
    format!(
        "ewp conformance: {} passed, {} skipped, {} failed",
        count(|verdict| matches!(verdict, Verdict::Pass)),
        count(|verdict| matches!(verdict, Verdict::Skip(_))),
        count(|verdict| matches!(verdict, Verdict::Fail(_))),
    )
}
