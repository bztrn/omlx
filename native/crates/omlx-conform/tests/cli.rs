// SPDX-License-Identifier: Apache-2.0
//! The `omlx-conform` binary: `ewp-fake`, `ewp` and `replay` with their exit codes.

use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_omlx-conform");

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn stdout(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_suite_passes_against_ewp_fake_and_sigterm_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("fake.sock");
    let socket_arg = socket.to_str().unwrap();
    let mut fake = Command::new(BIN)
        .args(["ewp-fake", "--uds", socket_arg])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(fake.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert_eq!(first, format!("listening {socket_arg}\n"));

    let output = run(&[
        "ewp",
        "--uds",
        socket_arg,
        "--model",
        "fake-llm",
        "--embedding-model",
        "fake-embed",
        "--rerank-model",
        "fake-rerank",
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output).last().map(String::as_str),
        Some("ewp conformance: 14 passed, 0 skipped, 0 failed")
    );

    let wrong_model = run(&["ewp", "--uds", socket_arg, "--model", "nope"]);
    assert_eq!(wrong_model.status.code(), Some(1));
    assert!(stdout(&wrong_model).contains(&"ok hello".to_owned()));

    let killed = Command::new("kill")
        .args(["-TERM", &fake.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    assert_eq!(fake.wait().unwrap().code(), Some(0));
    assert!(!socket.exists());
}

#[test]
fn replay_exit_codes_tell_differences_from_errors() {
    let dir = tempfile::tempdir().unwrap();
    let masks = dir.path().join("masks.json");
    std::fs::write(
        &masks,
        r#"{"version":1,"ignore_response_headers":[],"mask_response_headers":[],"rules":[]}"#,
    )
    .unwrap();
    let goldens = dir.path().join("none.jsonl");
    std::fs::write(&goldens, "").unwrap();
    let empty = run(&[
        "replay",
        "--base-url",
        "http://testserver",
        "--goldens",
        goldens.to_str().unwrap(),
        "--masks",
        masks.to_str().unwrap(),
    ]);
    assert_eq!(empty.status.code(), Some(0));
    assert_eq!(stdout(&empty), ["replay: 0 exchanges, 0 with differences"]);

    std::fs::write(&masks, r#"{"version":2}"#).unwrap();
    let broken = run(&[
        "replay",
        "--base-url",
        "http://testserver",
        "--goldens",
        goldens.to_str().unwrap(),
        "--masks",
        masks.to_str().unwrap(),
    ]);
    assert_eq!(broken.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&broken.stderr).starts_with("omlx-conform: masks file"),
        "{broken:?}"
    );
}
