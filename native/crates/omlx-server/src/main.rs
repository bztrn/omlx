// SPDX-License-Identifier: Apache-2.0

use std::ffi::OsString;
use std::future::pending;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use nix::sys::signal::Signal;
use omlx_server::headers::Scheme;
use omlx_server::proxy::Upstream;
use omlx_server::routes::BUILTIN;
use omlx_server::serve::{self, FrontDoor};
use omlx_server::supervisor::{self, Host};
use omlx_server::tls;
use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinHandle;
use tracing::Level;

const DRAIN: Duration = Duration::from_secs(5);

/// The oMLX front door: owns the listening sockets and forwards to an engine host.
#[derive(Parser)]
#[command(name = "omlx-server", version)]
struct Arguments {
    /// Serve plain HTTP on HOST:PORT. Repeat for more addresses.
    #[arg(long, value_name = "HOST:PORT")]
    listen: Vec<String>,
    /// Serve HTTPS on HOST:PORT. Repeat for more addresses.
    #[arg(long, value_name = "HOST:PORT", requires_all = ["tls_cert", "tls_key"])]
    tls_listen: Vec<String>,
    /// PEM certificate chain for HTTPS, server certificate first.
    #[arg(long, value_name = "FILE")]
    tls_cert: Option<PathBuf>,
    /// PEM private key that matches --tls-cert.
    #[arg(long, value_name = "FILE")]
    tls_key: Option<PathBuf>,
    /// Unix socket of the engine host.
    #[arg(long, value_name = "PATH", required_unless_present = "reap_host")]
    upstream_uds: Option<PathBuf>,
    /// One of trace, debug, info, warning, error, critical.
    #[arg(long, default_value = "info")]
    log_level: String,
    /// Engine host command to start and supervise. Without it the socket must be served already.
    #[arg(last = true, value_name = "COMMAND")]
    host: Vec<OsString>,
    /// Run as the reaper of the host with this pid; started by the front door itself.
    #[arg(long = supervisor::REAP_HOST, hide = true, exclusive = true, value_name = "PID",
          value_parser = clap::value_parser!(i32).range(2..))]
    reap_host: Option<i32>,
}

fn level(name: &str) -> Level {
    match name {
        "trace" => Level::TRACE,
        "debug" => Level::DEBUG,
        "warning" => Level::WARN,
        "error" | "critical" => Level::ERROR,
        _ => Level::INFO,
    }
}

/// Stop accepting and ask the open client connections to close.
fn stop_accepting(accepting: &mut Vec<JoinHandle<()>>, door: &FrontDoor) {
    for task in accepting.drain(..) {
        task.abort();
    }
    door.shut_down();
}

/// Give the client connections time to deliver what the host already answered.
async fn drain(door: &FrontDoor) {
    let _ = tokio::time::timeout(DRAIN, door.closed()).await;
}

async fn host_exit(host: &mut Option<Host>) -> std::io::Result<ExitStatus> {
    match host {
        Some(host) => host.wait().await,
        None => pending().await,
    }
}

fn main() -> anyhow::Result<()> {
    let arguments = Arguments::parse();
    if let Some(host) = arguments.reap_host {
        return Ok(supervisor::reap(host)?);
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(arguments))
}

async fn run(arguments: Arguments) -> anyhow::Result<()> {
    let socket = arguments
        .upstream_uds
        .context("give the --upstream-uds of the engine host")?;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level(&arguments.log_level))
        .init();

    let acceptor = match (&arguments.tls_cert, &arguments.tls_key) {
        (Some(certificate), Some(key)) => Some(tls::acceptor(certificate, key)?),
        _ => None,
    };
    let mut listeners = Vec::new();
    for (addresses, scheme) in [
        (&arguments.listen, Scheme::Http),
        (&arguments.tls_listen, Scheme::Https),
    ] {
        for address in addresses {
            let listener = serve::bind(address)
                .await
                .with_context(|| format!("cannot bind {address}"))?;
            listeners.push((listener, scheme));
        }
    }
    anyhow::ensure!(
        !listeners.is_empty(),
        "give at least one --listen or --tls-listen address"
    );
    for (listener, scheme) in &listeners {
        let address = listener.local_addr()?;
        match scheme {
            Scheme::Http => println!("Binding server at http://{address}"),
            Scheme::Https => println!("Binding HTTPS at https://{address}"),
        }
    }

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut host = match arguments.host.is_empty() {
        true => None,
        false => Some(Host::spawn(&arguments.host).context("cannot start the engine host")?),
    };
    let upstream = Upstream::new(socket);
    let door = Arc::new(FrontDoor::new(upstream.clone(), BUILTIN));

    let mut accepting = Vec::new();
    let mut ready = Box::pin(supervisor::healthy(&upstream));
    let mut started = false;
    loop {
        let received = tokio::select! {
            () = &mut ready, if !started => {
                started = true;
                for (listener, scheme) in listeners.drain(..) {
                    let address = listener.local_addr()?;
                    let tls = match scheme {
                        Scheme::Http => {
                            println!("Starting server at http://{address}");
                            None
                        }
                        Scheme::Https => {
                            println!("Starting HTTPS at https://{address}");
                            acceptor.clone()
                        }
                    };
                    accepting.push(tokio::spawn(serve::accept(listener, tls, door.clone())));
                }
                continue;
            }
            status = host_exit(&mut host) => {
                let status = status?;
                drop(host.take());
                stop_accepting(&mut accepting, &door);
                drain(&door).await;
                supervisor::exit_like(status)
            }
            _ = terminate.recv() => Signal::SIGTERM,
            _ = interrupt.recv() => Signal::SIGINT,
        };
        stop_accepting(&mut accepting, &door);
        listeners.clear();
        match &host {
            Some(host) => host.signal(received),
            None => {
                drain(&door).await;
                return Ok(());
            }
        }
    }
}
