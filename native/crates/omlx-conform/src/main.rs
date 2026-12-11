// SPDX-License-Identifier: Apache-2.0
//! `omlx-conform`: replay HTTP goldens, run the EWP suite, serve the fake EWP host.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use omlx_conform::ewp_suite::{self, SuiteOptions, Verdict};
use omlx_conform::golden;
use omlx_conform::masks::Masks;
use omlx_conform::replay::{Target, replay};
use omlx_ewp::client::EwpClient;
use omlx_ewp::fake::FakeHost;
use tokio::signal::unix::{SignalKind, signal};

#[derive(Debug, Parser)]
#[command(name = "omlx-conform", about = "oMLX conformance tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Replay golden HTTP exchanges and report every difference.
    Replay {
        /// Server address, e.g. http://127.0.0.1:8000; also the Host header.
        #[arg(long)]
        base_url: String,
        /// Connect to this Unix socket instead of the address of --base-url.
        #[arg(long)]
        uds: Option<PathBuf>,
        /// A .jsonl file or a directory of them.
        #[arg(long)]
        goldens: PathBuf,
        /// The masks file declaring volatile fields.
        #[arg(long)]
        masks: PathBuf,
        /// Write the received responses to this .jsonl file.
        #[arg(long)]
        emit: Option<PathBuf>,
        /// Longest wait for one response.
        #[arg(long, default_value_t = 60)]
        timeout_seconds: u64,
    },
    /// Run the EWP v1 conformance suite against a host.
    Ewp {
        /// The Unix socket of the host.
        #[arg(long)]
        uds: PathBuf,
        /// A generation model the host serves.
        #[arg(long)]
        model: String,
        /// An embedding model; without it the embeddings check is skipped.
        #[arg(long)]
        embedding_model: Option<String>,
        /// A rerank model; without it the rerank check is skipped.
        #[arg(long)]
        rerank_model: Option<String>,
    },
    /// Serve the fake EWP host until SIGTERM or SIGINT.
    EwpFake {
        /// The Unix socket to listen on.
        #[arg(long)]
        uds: PathBuf,
    },
}

async fn run(command: Command) -> Result<bool> {
    let mut stdout = std::io::stdout().lock();
    match command {
        Command::Replay {
            base_url,
            uds,
            goldens,
            masks,
            emit,
            timeout_seconds,
        } => {
            let target = Target::new(&base_url, uds)?;
            let masks_text =
                std::fs::read_to_string(&masks).with_context(|| masks.display().to_string())?;
            let masks = Masks::parse(&masks_text)?;
            let exchanges = golden::load(&goldens)?;
            let timeout = Duration::from_secs(timeout_seconds);
            let outcomes = replay(&target, &masks, &exchanges, timeout).await?;
            if let Some(path) = emit {
                let mut lines = String::new();
                for outcome in &outcomes {
                    lines.push_str(&serde_json::to_string(outcome)?);
                    lines.push('\n');
                }
                std::fs::write(&path, lines).with_context(|| path.display().to_string())?;
            }
            let mut different = 0;
            for outcome in &outcomes {
                different += usize::from(!outcome.differences.is_empty());
                for line in outcome.lines() {
                    writeln!(stdout, "{line}")?;
                }
            }
            writeln!(
                stdout,
                "replay: {} exchanges, {different} with differences",
                outcomes.len()
            )?;
            Ok(different == 0)
        }
        Command::Ewp {
            uds,
            model,
            embedding_model,
            rerank_model,
        } => {
            let options = SuiteOptions {
                model,
                embedding_model,
                rerank_model,
            };
            let results = ewp_suite::run(&EwpClient::new(uds), &options).await;
            for result in &results {
                writeln!(stdout, "{}", result.line())?;
            }
            writeln!(stdout, "{}", ewp_suite::summary(&results))?;
            Ok(results
                .iter()
                .all(|result| !matches!(result.verdict, Verdict::Fail(_))))
        }
        Command::EwpFake { uds } => {
            let listener = omlx_ewp::server::bind(&uds)?;
            writeln!(stdout, "listening {}", uds.display())?;
            stdout.flush()?;
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            axum::serve(listener, FakeHost::new().router())
                .with_graceful_shutdown(async move {
                    tokio::select! {
                        _ = terminate.recv() => {}
                        _ = interrupt.recv() => {}
                    }
                })
                .await?;
            std::fs::remove_file(&uds)?;
            Ok(true)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse().command).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("omlx-conform: {error:#}");
            ExitCode::from(2)
        }
    }
}
