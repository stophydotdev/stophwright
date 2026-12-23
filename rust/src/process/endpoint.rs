//! Waiting for a started Chromium to say where DevTools listens.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rustix::process::Pid;

use super::READY_TIMEOUT;
use super::status::exit_of;
use crate::poll;

const READY_POLL: Duration = Duration::from_millis(1);

/// Chromium writes `DevToolsActivePort` only when it picks the port itself, so the port is
/// always 0.
pub(super) fn wait_for_endpoint(
    pid: Pid,
    ready: &Path,
    stop: &AtomicBool,
) -> Result<String, String> {
    let endpoint = poll::until(READY_TIMEOUT, READY_POLL, || {
        if stop.load(Ordering::SeqCst) {
            return Some(Err("stopped before chromium was ready".to_owned()));
        }
        let written = fs::read_to_string(ready).ok();
        if let Some(url) = written.as_deref().and_then(endpoint_from) {
            return Some(Ok(url));
        }
        let exited = exit_of(pid);
        exited.map(|status| Err(format!("chromium exited before it was ready: {status}")))
    });
    let seconds = READY_TIMEOUT.as_secs();
    let late = format!("chromium did not open DevTools within {seconds} seconds");
    endpoint.unwrap_or(Err(late))
}

pub(super) fn endpoint_from(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    path.starts_with("/devtools/browser/")
        .then(|| format!("ws://127.0.0.1:{port}{path}"))
}
