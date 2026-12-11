// SPDX-License-Identifier: Apache-2.0
//! The `omlx-server` binary: supervision of the engine host and start-up order.

mod common;

use std::convert::Infallible;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::routing::get;
use futures_util::stream;
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill, killpg};
use nix::sys::stat::Mode;
use nix::unistd::{Pid, mkfifo};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::{TcpStream, UnixListener};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::Notify;

use common::{PATIENCE, read_answer, read_until, serve_on};

struct Door {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
    address: String,
}

impl Door {
    /// Start the binary with an unused socket path and `script` as the engine host.
    fn with_host(script: &str) -> Self {
        Self::start(&[
            "--listen",
            "127.0.0.1:0",
            "--upstream-uds",
            "/nonexistent/host.sock",
            "--",
            "sh",
            "-c",
            script,
        ])
    }

    /// Start the binary with `script` as the engine host and a stand-in serving `/health` at `socket`.
    fn serving(socket: &Path, script: &str) -> Self {
        serve_on(
            socket,
            Router::new().route("/health", get(|| async { "up" })),
        );
        Self::start(&[
            "--listen",
            "127.0.0.1:0",
            "--upstream-uds",
            socket.to_str().unwrap(),
            "--",
            "sh",
            "-c",
            script,
        ])
    }

    fn start(arguments: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_omlx-server"))
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Self {
            child,
            output,
            address: String::new(),
        }
    }

    async fn line(&mut self) -> String {
        tokio::time::timeout(PATIENCE, self.output.next_line())
            .await
            .expect("the front door printed nothing")
            .unwrap()
            .expect("the front door closed its output")
    }

    async fn status(&mut self) -> std::process::ExitStatus {
        tokio::time::timeout(PATIENCE, self.child.wait())
            .await
            .expect("the front door kept running")
            .unwrap()
    }

    fn signal(&self, signal: Signal) {
        let id = self.child.id().unwrap();
        kill(Pid::from_raw(id.cast_signed()), signal).unwrap();
    }

    /// Read lines until `Starting server` and `count` lines of the host have arrived, in any
    /// order; the host's lines are returned.
    async fn started(&mut self, count: usize) -> Vec<String> {
        let (mut others, mut starting) = (Vec::new(), false);
        while !starting || others.len() < count {
            let line = self.line().await;
            if let Some(address) = line.strip_prefix("Starting server at http://") {
                self.address = address.to_owned();
                starting = true;
            } else if !line.starts_with("Binding server at http://") {
                others.push(line);
            }
        }
        others
    }

    /// The reaper processes the front door started, found by their parent and hidden flag.
    fn reapers(&self) -> Vec<Pid> {
        let parent = self.child.id().unwrap().to_string();
        let listing = std::process::Command::new("ps")
            .args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "args="])
            .output()
            .unwrap();
        String::from_utf8(listing.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let pid = fields.next()?;
                let ppid = fields.next()?;
                let reaper = ppid == parent && fields.any(|field| field == "--reap-host");
                reaper.then(|| Pid::from_raw(pid.parse().unwrap()))
            })
            .collect()
    }
}

/// The process group a host script leads; killed when the test ends so a failure leaves none behind.
struct Strays(Pid);

impl Drop for Strays {
    fn drop(&mut self) {
        let _ = killpg(self.0, Signal::SIGKILL);
    }
}

fn strays(pid: &str) -> Strays {
    Strays(Pid::from_raw(pid.parse().unwrap()))
}

#[tokio::test]
async fn the_exit_code_of_the_host_becomes_the_exit_code() {
    let mut door = Door::with_host("exit 7");
    assert_eq!(door.status().await.code(), Some(7));
}

#[tokio::test]
async fn a_signal_that_ends_the_host_ends_the_front_door_the_same_way() {
    for (script, number) in [("kill -TERM $$", 15), ("kill -KILL $$", 9)] {
        let mut door = Door::with_host(script);
        let status = door.status().await;
        assert_eq!(
            (status.code(), status.signal()),
            (None, Some(number)),
            "{script}"
        );
    }
}

#[tokio::test]
async fn termination_is_passed_to_the_host() {
    for (signal, code) in [(Signal::SIGTERM, 42), (Signal::SIGINT, 43)] {
        let script = "sleep 600 & trap \"kill $!; exit 42\" TERM; trap \"kill $!; exit 43\" INT; echo ready; wait";
        let mut door = Door::with_host(script);
        assert!(
            door.line()
                .await
                .starts_with("Binding server at http://127.0.0.1:")
        );
        assert_eq!(door.line().await, "ready");
        door.signal(signal);
        assert_eq!(door.status().await.code(), Some(code));
    }
}

#[tokio::test]
async fn the_host_reads_end_of_file_when_the_front_door_is_killed() {
    // A child in its own process group survives the reaper and reports the end of the lifeline.
    let mut door = Door::with_host(
        "exec perl -e '$| = 1; if (my $child = fork) { waitpid($child, 0); exit } \
         setpgrp(0, 0); print \"ready $$\\n\"; 1 while sysread(STDIN, my $buffer, 4096); \
         print \"lifeline closed\\n\"'",
    );
    assert!(
        door.line()
            .await
            .starts_with("Binding server at http://127.0.0.1:")
    );
    let ready = door.line().await;
    let _strays = strays(ready.strip_prefix("ready ").unwrap());
    door.signal(Signal::SIGKILL);
    assert_eq!(door.status().await.signal(), Some(9));
    assert_eq!(door.line().await, "lifeline closed");
}

#[tokio::test]
async fn a_host_that_ignores_its_lifeline_dies_with_a_killed_front_door() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let mut door = Door::serving(&socket, "sleep 600 & echo $$; while :; do sleep 600; done");
    let printed = door.started(1).await;
    let _strays = strays(&printed[0]);
    door.signal(Signal::SIGKILL);
    assert_eq!(door.status().await.signal(), Some(9));
    // Every holder of the output pipe is gone: the host, its child and the reaper.
    let end = tokio::time::timeout(Duration::from_secs(2), door.output.next_line()).await;
    assert_eq!(
        end.expect("the host outlived the front door by 2 s")
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn an_orderly_shutdown_leaves_no_reaper() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let mut door = Door::serving(
        &socket,
        "sleep 600 & trap \"kill $!; exit 42\" TERM; echo $$; wait",
    );
    let printed = door.started(1).await;
    let _strays = strays(&printed[0]);
    let reapers = door.reapers();
    assert_eq!(reapers.len(), 1, "{reapers:?}");
    door.signal(Signal::SIGTERM);
    assert_eq!(door.status().await.code(), Some(42));
    assert_eq!(kill(reapers[0], None), Err(Errno::ESRCH));
}

#[tokio::test]
async fn a_host_that_exits_on_its_own_leaves_no_reaper() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let mut door = Door::serving(
        &socket,
        "sleep 600 & trap \"kill $!; exit 5\" TERM; echo $$; wait",
    );
    let printed = door.started(1).await;
    let strays = strays(&printed[0]);
    let reapers = door.reapers();
    assert_eq!(reapers.len(), 1, "{reapers:?}");
    kill(strays.0, Signal::SIGTERM).unwrap();
    assert_eq!(door.status().await.code(), Some(5));
    assert_eq!(kill(reapers[0], None), Err(Errno::ESRCH));
}

#[tokio::test]
async fn requests_wait_for_the_host_instead_of_failing() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let mut door = Door::start(&[
        "--listen",
        "127.0.0.1:0",
        "--upstream-uds",
        socket.to_str().unwrap(),
    ]);
    let bound = door.line().await;
    let address = bound
        .strip_prefix("Binding server at http://")
        .unwrap()
        .to_owned();

    let mut early = TcpStream::connect(&address).await.unwrap();
    early
        .write_all(b"GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    serve_on(
        &socket,
        Router::new().route("/health", get(|| async { "up" })),
    );

    assert_eq!(
        door.line().await,
        format!("Starting server at http://{address}")
    );
    let answer = read_answer(&mut early).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "up"));

    door.signal(Signal::SIGTERM);
    assert_eq!(door.status().await.code(), Some(0));
}

#[tokio::test]
async fn a_probe_stuck_on_a_silent_socket_gives_way_to_a_fresh_one() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let silent = UnixListener::bind(&socket).unwrap();
    let mut door = Door::start(&[
        "--listen",
        "127.0.0.1:0",
        "--upstream-uds",
        socket.to_str().unwrap(),
    ]);
    let address = door
        .line()
        .await
        .strip_prefix("Binding server at http://")
        .unwrap()
        .to_owned();
    let (_probe, _) = tokio::time::timeout(PATIENCE, silent.accept())
        .await
        .expect("the front door never probed")
        .unwrap();

    std::fs::remove_file(&socket).unwrap();
    serve_on(
        &socket,
        Router::new().route("/health", get(|| async { "up" })),
    );
    let started = tokio::time::timeout(Duration::from_secs(5), door.output.next_line()).await;
    assert_eq!(
        started
            .expect("the front door kept waiting on the silent socket")
            .unwrap(),
        Some(format!("Starting server at http://{address}"))
    );
    door.signal(Signal::SIGTERM);
    assert_eq!(door.status().await.code(), Some(0));
}

/// A front door whose host, on SIGTERM, prints `stopping` and exits once a line arrives
/// on the returned FIFO; its stand-in serves `/health` and a `/stream` that sends one
/// event, then a second after the returned notification.
async fn stopping_door(directory: &Path) -> (Door, Strays, PathBuf, Arc<Notify>) {
    let socket = directory.join("host.sock");
    let fifo = directory.join("exit.fifo");
    mkfifo(&fifo, Mode::S_IRWXU).unwrap();
    let release = Arc::new(Notify::new());
    let gate = release.clone();
    let app = Router::new()
        .route("/health", get(|| async { "up" }))
        .route(
            "/stream",
            get(move || async move {
                Body::from_stream(stream::unfold(0u8, move |step| {
                    let gate = gate.clone();
                    async move {
                        match step {
                            0 => {
                                Some((Ok::<_, Infallible>(Bytes::from_static(b"data: one\n\n")), 1))
                            }
                            1 => {
                                gate.notified().await;
                                Some((Ok(Bytes::from_static(b"data: two\n\n")), 2))
                            }
                            _ => None,
                        }
                    }
                }))
            }),
        );
    serve_on(&socket, app);
    let script = format!(
        "sleep 600 & trap \"kill $!; echo stopping; read line < '{}'; exit 0\" TERM; echo $$; wait",
        fifo.display()
    );
    let mut door = Door::start(&[
        "--listen",
        "127.0.0.1:0",
        "--upstream-uds",
        socket.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        &script,
    ]);
    let printed = door.started(1).await;
    let strays = strays(&printed[0]);
    (door, strays, fifo, release)
}

/// Read until the front door closes `stream`, well before the 5 s keep-alive timeout would.
async fn closed(stream: &mut TcpStream) -> String {
    let mut received = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut received))
        .await
        .expect("the front door kept the connection open")
        .unwrap();
    String::from_utf8(received).unwrap()
}

#[tokio::test]
async fn shutdown_closes_an_idle_keep_alive_connection() {
    let directory = tempfile::tempdir().unwrap();
    let (mut door, _strays, fifo, _release) = stopping_door(directory.path()).await;
    let mut client = TcpStream::connect(&door.address).await.unwrap();
    client
        .write_all(b"GET /health HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    let answer = read_answer(&mut client).await;
    assert_eq!((answer.status, answer.body.as_str()), (200, "up"));

    door.signal(Signal::SIGTERM);
    assert_eq!(door.line().await, "stopping");
    assert_eq!(closed(&mut client).await, "");
    tokio::fs::write(&fifo, "exit\n").await.unwrap();
    assert_eq!(door.status().await.code(), Some(0));
}

#[tokio::test]
async fn shutdown_lets_a_stream_in_flight_finish() {
    let directory = tempfile::tempdir().unwrap();
    let (mut door, _strays, fifo, release) = stopping_door(directory.path()).await;
    let mut client = TcpStream::connect(&door.address).await.unwrap();
    client
        .write_all(b"GET /stream HTTP/1.1\r\nhost: testserver\r\n\r\n")
        .await
        .unwrap();
    let mut text = String::new();
    read_until(&mut client, &mut text, "data: one\n\n").await;

    door.signal(Signal::SIGTERM);
    assert_eq!(door.line().await, "stopping");
    release.notify_one();
    text.push_str(&closed(&mut client).await);
    let (_, body) = text.split_once("\r\n\r\n").unwrap();
    assert_eq!(
        body,
        "B\r\ndata: one\n\n\r\nB\r\ndata: two\n\n\r\n0\r\n\r\n"
    );
    tokio::fs::write(&fifo, "exit\n").await.unwrap();
    assert_eq!(door.status().await.code(), Some(0));
}

#[tokio::test]
async fn a_taken_port_is_reported_and_fails() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap().to_string();
    let mut door = Door::start(&[
        "--listen",
        &address,
        "--upstream-uds",
        "/nonexistent/host.sock",
    ]);
    assert_eq!(door.status().await.code(), Some(1));
    let mut errors = String::new();
    door.child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .await
        .unwrap();
    assert!(
        errors.starts_with(&format!("Error: cannot bind {address}\n")),
        "{errors}"
    );
}
