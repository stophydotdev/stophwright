//! Asking whether a pooled browser still answers, within a probe's time.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use super::manager::{Lease, Manager};
use crate::cdp::Connection;
use crate::error::Result;

/// How long a browser that a read timed out on may take to answer a DevTools call before it
/// counts as hung.
const PROBE: Duration = Duration::from_secs(2);

/// Asks whether the browser of a slot whose read timed out still answers, on a thread of its own so
/// the read returns by its deadline. The slot counts as lost if no thread starts for it.
pub(crate) fn judge_later(mut pooled: r2d2::PooledConnection<Manager>, lease: Lease) {
    pooled.lost = true;
    let judge = move || {
        pooled.lost = !answers(&pooled.browser.ws_url);
        drop(lease);
        drop(pooled);
    };
    let name = "stophwright-probe".to_owned();
    thread::Builder::new()
        .name(name)
        .spawn(judge)
        .map(drop)
        .ok();
}

/// A read that timed out on a slow page leaves its browser healthy; one on a hung browser does not.
pub(crate) fn answers(ws_url: &str) -> bool {
    let until = Instant::now() + PROBE;
    answering(Connection::open_until(ws_url, until), until).is_some()
}

/// `opened`, once its browser answered a DevTools call on it before `until`.
pub(crate) fn answering(opened: Result<Connection>, until: Instant) -> Option<Connection> {
    let mut connection = opened.ok()?;
    let method = "Browser.getVersion";
    let sent = connection.send(method, json!({}), None).ok()?;
    let left = until.saturating_duration_since(Instant::now());
    connection.reply(sent, method, left).ok()?;
    Some(connection)
}
