//! Blocking Media Foundation calls with a time limit (decision record for Windows capture).
//!
//! A camera driver can block a call for ever, for example after the camera is pulled out at a
//! bad moment. Each call runs on a new thread, and the caller waits at most [`CALL_LIMIT`]. A
//! call that does not end in time leaves its thread behind (Windows cannot stop it), and the
//! camera is lost. The runner then opens the camera again, with new objects.

use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, anyhow};

use super::com;

/// The longest wait for one blocking call.
pub const CALL_LIMIT: Duration = Duration::from_secs(5);

/// The error of a call that did not end in time. [`is_hang`] finds it.
#[derive(Debug)]
pub struct Hang(pub String);

impl std::fmt::Display for Hang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} did not end in {} s: the camera does not answer",
            self.0,
            CALL_LIMIT.as_secs()
        )
    }
}

impl std::error::Error for Hang {}

/// Whether an error came from a call that did not end in time.
pub fn is_hang(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Hang>().is_some()
}

/// Runs `f` on a new thread in the MTA and waits at most [`CALL_LIMIT`].
pub fn call<T, F>(what: &str, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mf-call".into())
        .spawn(move || {
            let r = com::init().and_then(|()| f());
            let _ = tx.send(r);
        })
        .map_err(|e| anyhow!("{what}: no thread: {e}"))?;
    match rx.recv_timeout(CALL_LIMIT) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Hang(what.to_string()).into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(anyhow!("{what}: the call panicked")),
    }
}
