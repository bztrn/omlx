// SPDX-License-Identifier: Apache-2.0
//! Supervision of the engine host: start it, pass signals on, share its fate.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use nix::sys::signal::{self, SigHandler, SigSet, Signal};
use nix::unistd::{Pid, getpgid};
use tokio::process::{Child, ChildStdin, Command};

use crate::proxy::Upstream;

const HEALTH_POLL: Duration = Duration::from_millis(25);

/// The hidden option that starts this binary as the reaper of the host with the given pid.
pub const REAP_HOST: &str = "reap-host";

/// A running engine host. Its stdin is the lifeline: a pipe whose write end only
/// the front door holds, so the host reads end-of-file when the front door is gone.
/// A reaper process beside it kills the host's process group when the front door
/// is gone, for a host too busy to act on the end of its lifeline.
pub struct Host {
    child: Child,
    _lifeline: ChildStdin,
    _reaper: Reaper,
}

// Its stdin is a lifeline of its own. Dropping it ends the reaper before that
// lifeline closes, so an orderly exit never triggers it.
struct Reaper(std::process::Child);

impl Drop for Reaper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Reaper {
    fn spawn(host: u32) -> io::Result<Self> {
        let child = std::process::Command::new(std::env::current_exe()?)
            .arg(format!("--{REAP_HOST}"))
            .arg(host.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()?;
        Ok(Self(child))
    }
}

impl Host {
    /// Start `command` in its own process group, so that a terminal's Ctrl-C reaches
    /// the host once, through the front door, and not a second time directly.
    pub fn spawn(command: &[OsString]) -> io::Result<Self> {
        let (program, arguments) = command
            .split_first()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty host command"))?;
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let lifeline = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("host started without a lifeline"))?;
        let reaper = match child.id().map(Reaper::spawn) {
            Some(Ok(reaper)) => reaper,
            failed => {
                let _ = child.start_kill();
                return Err(match failed {
                    Some(Err(error)) => error,
                    _ => io::Error::other("the host exited before its reaper started"),
                });
            }
        };
        Ok(Self {
            child,
            _lifeline: lifeline,
            _reaper: reaper,
        })
    }

    /// Deliver `signal` to the host. A host that already exited is not an error.
    pub fn signal(&self, signal: Signal) {
        if let Some(id) = self.child.id() {
            let _ = signal::kill(Pid::from_raw(id.cast_signed()), signal);
        }
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}

/// Run as the reaper of `host`: wait for the lifeline on stdin to end, then kill the
/// process group `host` leads, if it still leads one. The reaper runs in a process group
/// of its own, so a terminal's Ctrl-C does not reach it, and blocks SIGINT and SIGTERM
/// as well; only SIGKILL from the front door ends it before its lifeline does.
pub fn reap(host: i32) -> io::Result<()> {
    let mut blocked = SigSet::empty();
    blocked.add(Signal::SIGINT);
    blocked.add(Signal::SIGTERM);
    blocked.thread_block()?;
    let mut stdin = io::stdin().lock();
    let mut buffer = [0u8; 64];
    loop {
        match stdin.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let leader = Pid::from_raw(host);
    // A pid that no longer leads its own group was reused; it is not the host.
    if getpgid(Some(leader)) == Ok(leader) {
        let _ = signal::killpg(leader, Signal::SIGKILL);
    }
    Ok(())
}

/// Resolve once the engine host answers `GET /health`.
pub async fn healthy(upstream: &Upstream) {
    while !upstream.answers_health().await {
        tokio::time::sleep(HEALTH_POLL).await;
    }
}

/// End this process the way the host ended: with its exit code, or by its signal.
/// A core-dumping signal is raised too, to mirror the status; on macOS that files a
/// crash report under omlx-server's name for a crash of the host.
pub fn exit_like(status: ExitStatus) -> ! {
    if let Some(number) = status.signal()
        && let Ok(signal) = Signal::try_from(number)
    {
        // SAFETY: restoring the default disposition installs no handler code.
        let _ = unsafe { signal::signal(signal, SigHandler::SigDfl) };
        let _ = signal::raise(signal);
    }
    std::process::exit(status.code().unwrap_or(1))
}
