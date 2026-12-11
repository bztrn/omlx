// SPDX-License-Identifier: Apache-2.0
//! The `omlx-server` binary: supervision of the engine host and start-up order.

mod common;

use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;

use axum::Router;
use axum::routing::get;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdout, Command};

use common::{PATIENCE, read_answer, serve_on};

struct Door {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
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

    fn start(arguments: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_omlx-server"))
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, output }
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
    let mut door = Door::with_host("echo ready; cat >/dev/null; echo lifeline closed");
    assert!(
        door.line()
            .await
            .starts_with("Binding server at http://127.0.0.1:")
    );
    assert_eq!(door.line().await, "ready");
    door.signal(Signal::SIGKILL);
    assert_eq!(door.status().await.signal(), Some(9));
    assert_eq!(door.line().await, "lifeline closed");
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
