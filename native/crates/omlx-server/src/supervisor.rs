// SPDX-License-Identifier: Apache-2.0
//! Supervision of the engine host: start it, pass signals on, share its fate.

use std::ffi::OsString;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use nix::sys::signal::{self, SigHandler, Signal};
use nix::unistd::Pid;
use tokio::process::{Child, ChildStdin, Command};

use crate::proxy::Upstream;

const HEALTH_POLL: Duration = Duration::from_millis(25);

/// A running engine host. Its stdin is the lifeline: a pipe whose write end only
/// the front door holds, so the host reads end-of-file when the front door is gone.
pub struct Host {
    child: Child,
    _lifeline: ChildStdin,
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
        Ok(Self {
            child,
            _lifeline: lifeline,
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

/// Resolve once the engine host answers `GET /health`.
pub async fn healthy(upstream: &Upstream) {
    while !upstream.answers_health().await {
        tokio::time::sleep(HEALTH_POLL).await;
    }
}

/// End this process the way the host ended: with its exit code, or by its signal.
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
