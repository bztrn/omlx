// SPDX-License-Identifier: Apache-2.0
//! `session_token sign SECRET REMEMBER NOW` prints a token;
//! `session_token verify SECRET TOKEN MAX_AGE NOW` prints `true` or `false`.

use omlx_auth::SessionSigner;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |text: &str| text.parse::<u64>().ok();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["sign", secret, remember, now] => match (remember.parse::<bool>().ok(), number(now)) {
            (Some(remember), Some(now)) => {
                println!(
                    "{}",
                    SessionSigner::new(secret).create_session_token(remember, now)
                );
                std::process::ExitCode::SUCCESS
            }
            _ => std::process::ExitCode::from(2),
        },
        ["verify", secret, token, max_age, now] => match (number(max_age), number(now)) {
            (Some(max_age), Some(now)) => {
                println!(
                    "{}",
                    SessionSigner::new(secret).verify_session_token(token, max_age, now)
                );
                std::process::ExitCode::SUCCESS
            }
            _ => std::process::ExitCode::from(2),
        },
        _ => {
            eprintln!(
                "usage: session_token sign SECRET REMEMBER NOW | verify SECRET TOKEN MAX_AGE NOW"
            );
            std::process::ExitCode::from(2)
        }
    }
}
