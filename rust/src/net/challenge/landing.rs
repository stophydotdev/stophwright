//! Judging the page a tab landed on, and waiting for a challenge on it to clear.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Challenge, Marker, gates, may_show, read};
use crate::browser::navigate;
use crate::browser::tab::Attached;
use crate::cdp::read::isolated;
use crate::cdp::{Connection, text};
use crate::error::{ErrorKind, Result};

const POLL: Duration = Duration::from_millis(250);

/// How many looks in a row must find no challenge on a page that was parsed but is still
/// loading, as one held up by an advert is, before it counts as cleared.
const CLEAN: u32 = 2;

/// How long a page still loading may take to show which challenge it is: a vendor's script
/// puts in the frame that tells one that clears from a block.
const TELLS_WITHIN: Duration = Duration::from_secs(1);

/// The challenge on the page the tab landed on and the address it showed at, after up to `wait` for
/// it to clear by itself.
///
/// The document is read only when `response`, which it came in, and the title leave a marker
/// possible: a renderer just done loading answers late.
pub(crate) fn landed(
    connection: &mut Connection,
    tab: &Attached,
    response: Option<Value>,
    wait: Duration,
) -> Result<Option<(Challenge, String)>> {
    if let Some(response) = &response {
        let info = connection.call("Target.getTargetInfo", json!({}), Some(&tab.session))?;
        let title = text(&info, "/targetInfo/title").unwrap_or_default();
        if !may_show(title, response) && !gated(connection, tab)? {
            return Ok(None);
        }
    }
    landed_shown(connection, tab, response, wait)
}

/// [`landed`] once [`may_show`] or [`gates`] said a marker may show, or no response came to judge
/// by.
pub(crate) fn landed_shown(
    connection: &mut Connection,
    tab: &Attached,
    response: Option<Value>,
    wait: Duration,
) -> Result<Option<(Challenge, String)>> {
    let started = Instant::now();
    let mut headers = response.and_then(|response| response.get("headers").cloned());
    let first = match read(connection, tab, headers.as_ref()) {
        Err(failure) if failure.code == ErrorKind::Protocol => return Ok(None),
        first => first?,
    };
    let (Some(mut shown), mut url, mut ready) = (first.marker(), first.url, first.ready) else {
        return Ok(None);
    };
    navigate::watch_responses(connection, tab)?;
    let mut status = None;
    let mut clean = 0;
    loop {
        let left = patience(&shown, ready, wait).saturating_sub(started.elapsed());
        if left.is_zero() || clean == CLEAN {
            let ended = Challenge::new(shown, clean > 0, started.elapsed());
            return Ok(Some((ended, url)));
        }
        let next = |event: &_| navigate::is_document(event, tab);
        match connection.wait_for(next, POLL.min(left), "a new document") {
            Ok(event) => {
                headers = event.params.pointer("/response/headers").cloned();
                status = event
                    .params
                    .pointer("/response/status")
                    .and_then(Value::as_u64);
            }
            Err(failure) if failure.code == ErrorKind::Timeout && !connection.spent() => {}
            Err(failure) => return Err(failure),
        }
        let now = match read(connection, tab, headers.as_ref()) {
            Err(failure) if failure.code == ErrorKind::Protocol => continue,
            now => now?,
        };
        let awaited = status.is_some_and(|status| now.status != status);
        clean = match now.marker() {
            Some(marker) => {
                (shown, url, ready) = (marker, now.url, now.ready);
                0
            }
            None if awaited || !now.parsed => 0,
            None if now.ready => CLEAN,
            None => clean + 1,
        };
    }
}

/// A challenge that cannot clear by itself is not waited on once its page is `ready`.
fn patience(shown: &Marker, ready: bool, wait: Duration) -> Duration {
    match (shown.clears(), ready) {
        (true, _) => wait,
        (false, false) => wait.min(TELLS_WITHIN),
        (false, true) => Duration::ZERO,
    }
}

/// A page that moves on as it is asked holds no element of [`gates`] yet.
fn gated(connection: &mut Connection, tab: &Attached) -> Result<bool> {
    let gates = Value::from(gates());
    let expression = format!("document.querySelector({gates}) !== null");
    match isolated(connection, (&tab.session, &tab.id), &expression) {
        Err(failure) if failure.code == ErrorKind::Protocol => Ok(false),
        found => Ok(found? == Value::Bool(true)),
    }
}

#[cfg(test)]
mod tests;
