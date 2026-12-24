//! Helpers that the integration tests share.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Sets a stop flag when it goes out of scope, also when an assert fails. Without it, a thread scope
/// waits for ever for the thread that reads the flag, and a failed test hangs.
pub struct StopOnDrop(pub Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
