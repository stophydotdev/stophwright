//! Waiting for a started Chromium to answer on its DevTools pipe.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rustix::process::Pid;

use super::READY_TIMEOUT;
use super::devtools::Devtools;
use super::status::exit_of;
use crate::poll;

const READY_POLL: Duration = Duration::from_millis(1);

pub(super) fn wait_until_ready(
    pid: Pid,
    devtools: &Devtools,
    stop: &AtomicBool,
) -> Result<(), String> {
    let answer = devtools.ask("Browser.getVersion", "{}");
    let ready = poll::until(READY_TIMEOUT, READY_POLL, || {
        if stop.load(Ordering::SeqCst) {
            return Some(Err("stopped before chromium was ready".to_owned()));
        }
        if answer.try_recv().is_ok() {
            return Some(Ok(()));
        }
        let exited = exit_of(pid);
        exited.map(|status| Err(format!("chromium exited before it was ready: {status}")))
    });
    let seconds = READY_TIMEOUT.as_secs();
    let late = format!("chromium did not open DevTools within {seconds} seconds");
    ready.unwrap_or(Err(late))
}
