// SPDX-License-Identifier: Apache-2.0
//! Send recorded requests to a server and compare its answers with the goldens.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use http::{Request, Uri, header};
use http_body_util::{BodyExt, Full};
use omlx_ewp::client::exchange;
use serde::Serialize;
use tokio::net::{TcpStream, UnixStream};

use crate::compare::compare;
use crate::golden::{Exchange, Payload, RecordedRequest, RecordedResponse};
use crate::masks::Masks;

/// Where requests are sent.
#[derive(Debug, Clone)]
pub struct Target {
    authority: String,
    address: String,
    uds: Option<PathBuf>,
}

impl Target {
    /// A target for `base_url` (`http://host[:port]`), reached over `uds` when given.
    pub fn new(base_url: &str, uds: Option<PathBuf>) -> Result<Self> {
        let uri: Uri = base_url.parse().context("--base-url")?;
        if uri.scheme_str() != Some("http") {
            bail!("--base-url must be an http:// URL");
        }
        let Some(authority) = uri.authority() else {
            bail!("--base-url has no host");
        };
        Ok(Self {
            authority: authority.to_string(),
            address: format!(
                "{}:{}",
                authority.host(),
                authority.port_u16().unwrap_or(80)
            ),
            uds,
        })
    }
}

fn build(target: &Target, recorded: &RecordedRequest) -> Result<Request<Full<Bytes>>> {
    let mut builder = Request::builder()
        .method(recorded.method.as_str())
        .uri(recorded.target.as_str())
        .header(header::HOST, &target.authority);
    for (name, value) in &recorded.headers {
        if !name.eq_ignore_ascii_case("host") {
            builder = builder.header(name, value);
        }
    }
    let body = recorded.payload.to_bytes()?;
    builder
        .body(Full::new(Bytes::from(body)))
        .context("recorded request")
}

/// Send one recorded request and read the whole answer.
pub async fn send(target: &Target, recorded: &RecordedRequest) -> Result<RecordedResponse> {
    let request = build(target, recorded)?;
    let (response, _connection) = match &target.uds {
        Some(path) => {
            let stream = UnixStream::connect(path)
                .await
                .with_context(|| format!("connect {}", path.display()))?;
            exchange(stream, request).await?
        }
        None => {
            let stream = TcpStream::connect(&target.address)
                .await
                .with_context(|| format!("connect {}", target.address))?;
            exchange(stream, request).await?
        }
    };
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = response.into_body().collect().await?.to_bytes();
    Ok(RecordedResponse {
        status,
        headers,
        payload: Payload::from_bytes(&body),
        complete: true,
    })
}

/// The result of replaying one exchange.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub test: String,
    pub seq: u32,
    pub method: String,
    pub target: String,
    pub differences: Vec<String>,
    pub response: RecordedResponse,
}

impl Outcome {
    /// One `DIFF` line per difference.
    pub fn lines(&self) -> Vec<String> {
        self.differences
            .iter()
            .map(|difference| {
                format!(
                    "DIFF {} #{} {} {}: {difference}",
                    self.test, self.seq, self.method, self.target
                )
            })
            .collect()
    }
}

/// Replay `exchanges` in order; each request may take at most `timeout`.
pub async fn replay(
    target: &Target,
    masks: &Masks,
    exchanges: &[Exchange],
    timeout: Duration,
) -> Result<Vec<Outcome>> {
    let mut outcomes = Vec::with_capacity(exchanges.len());
    for golden in exchanges {
        let label = format!("{} #{}", golden.test, golden.seq);
        let actual = tokio::time::timeout(timeout, send(target, &golden.request))
            .await
            .with_context(|| format!("{label}: no answer within {timeout:?}"))?
            .with_context(|| label.clone())?;
        let path = golden
            .request
            .target
            .split_once('?')
            .map_or(golden.request.target.as_str(), |(path, _)| path);
        let differences = compare(
            masks,
            path,
            &golden.response,
            &golden.response.payload.to_bytes()?,
            &actual,
            &actual.payload.to_bytes()?,
        );
        outcomes.push(Outcome {
            test: golden.test.clone(),
            seq: golden.seq,
            method: golden.request.method.clone(),
            target: golden.request.target.clone(),
            differences,
            response: actual,
        });
    }
    Ok(outcomes)
}
