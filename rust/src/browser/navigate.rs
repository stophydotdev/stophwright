//! Moving a tab and capturing it. Nothing here runs script in the page.

mod newest;
mod open;

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::browser::tab::{self, Attached};
use crate::cdp::{Connection, Event, field, text};
use crate::error::{Error, ErrorKind, Result};
use crate::net::challenge;
pub(crate) use open::{Navigated, navigate};

/// How long a navigation may take to reach its load event when no deadline bounds it.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// Opens `url` in the tab and waits for that document's load event. Returns the response the
/// document came in, as `Network.Response`, when one came, and forgets that of an earlier one.
pub(crate) fn goto(
    connection: &mut Connection,
    tab: &Attached,
    url: &str,
) -> Result<Option<Value>> {
    tab::watch_lifecycle(connection, tab)?;
    let earlier = |event: &Event| is_document(event, tab);
    while connection
        .wait_for(earlier, Duration::ZERO, "an earlier page")
        .is_ok()
    {}
    watch_responses(connection, tab)?;
    navigate(connection, tab, url, None).map(|navigated| navigated.response)
}

/// Whether the document `loader` reached the lifecycle state `name` within `within`. Fails only
/// when more than the wait ran out, as once the read's deadline passed.
pub(crate) fn reached_within(
    connection: &mut Connection,
    tab: &Attached,
    (name, loader): (&str, &str),
    within: Duration,
) -> Result<bool> {
    came_within(connection, lifecycle(tab, name, loader), within, name)
}

/// [`reached_within`] for any event `wanted` accepts.
pub(crate) fn came_within(
    connection: &mut Connection,
    wanted: impl Fn(&Event) -> bool,
    within: Duration,
    what: &str,
) -> Result<bool> {
    match connection.wait_for(wanted, within, what) {
        Ok(_) => Ok(true),
        Err(failure) if failure.code == ErrorKind::Timeout && !connection.spent() => Ok(false),
        Err(failure) => Err(failure),
    }
}

/// Whether `event` says a document in the tab's main frame, whichever it shows, loaded.
pub(crate) fn load_fired(tab: &Attached) -> impl Fn(&Event) -> bool {
    |event| event.method == "Page.loadEventFired" && event.session.as_deref() == Some(&tab.session)
}

/// Whether `event` says the document `loader` in the tab's main frame reached the lifecycle
/// state `name`, such as `load`.
pub(crate) fn lifecycle<'a>(
    tab: &'a Attached,
    name: &'a str,
    loader: &'a str,
) -> impl Fn(&Event) -> bool + 'a {
    let wanted = [
        ("/name", name),
        ("/frameId", &tab.id),
        ("/loaderId", loader),
    ];
    move |event| {
        event.method == "Page.lifecycleEvent"
            && event.session.as_deref() == Some(&tab.session)
            && wanted
                .iter()
                .all(|(key, value)| text(&event.params, key) == Some(value))
    }
}

/// Turns on `Network.responseReceived`, for [`arrive`] to read the new document's response.
/// Nothing waits for the answer: a session runs its commands in order, and a page that
/// reports no response still loads.
pub(crate) fn watch_responses(connection: &mut Connection, tab: &Attached) -> Result<()> {
    connection.send("Network.enable", json!({}), Some(&tab.session))?;
    Ok(())
}

/// Waits for `done` and returns the response of the main frame's new document when it came first.
///
/// Network events stop once it came, as the page's own requests would flood the connection, unless
/// another reader of this connection counts on them, or the response may be a challenge: one that
/// clears loads the page again, and only the next response tells.
fn arrive(
    connection: &mut Connection,
    tab: &Attached,
    done: impl Fn(&Event) -> bool,
    what: &str,
) -> Result<Option<Value>> {
    let limit = patience(connection);
    let deadline = Instant::now() + limit;
    let wanted = |event: &Event| is_document(event, tab) || done(event);
    let first = connection.wait_for(wanted, limit, what)?;
    let came = is_document(&first, tab);
    let response = first.params.get("response").filter(|_| came);
    let challenged = response.is_some_and(|response| challenge::may_show("", response));
    if !challenged && !connection.keeps("Network.enable") {
        connection.send("Network.disable", json!({}), Some(&tab.session))?;
    }
    if came {
        let left = deadline.saturating_duration_since(Instant::now());
        connection.wait_for(done, left, what)?;
    }
    Ok(response.cloned())
}

fn patience(connection: &Connection) -> Duration {
    connection.time_left().unwrap_or(LOAD_TIMEOUT)
}

/// Whether the event is the response of a new document in the tab's main frame.
pub(crate) fn is_document(event: &Event, tab: &Attached) -> bool {
    event.method == "Network.responseReceived"
        && event.session.as_deref() == Some(&tab.session)
        && text(&event.params, "/type") == Some("Document")
        && text(&event.params, "/frameId") == Some(&tab.id)
}

/// A PNG of the viewport, or of the whole page when `full` is set, then with the page's width in
/// CSS pixels.
pub(crate) fn screenshot(
    connection: &mut Connection,
    tab: &Attached,
    full: bool,
) -> Result<(Vec<u8>, Option<f64>)> {
    let session = Some(tab.session.as_str());
    let (params, width) = if full {
        let metrics = connection.call("Page.getLayoutMetrics", json!({}), session)?;
        let size = |name| {
            metrics
                .pointer(&format!("/cssContentSize/{name}"))?
                .as_f64()
        };
        let size = size("width").zip(size("height"));
        let no_size = || {
            Error::new(
                ErrorKind::Protocol,
                "Page.getLayoutMetrics returned no size",
            )
        };
        let (wide, high) = size.ok_or_else(no_size)?;
        let clip = json!({"x": 0, "y": 0, "width": wide, "height": high, "scale": 1});
        let params = json!({"format": "png", "optimizeForSpeed": true, "captureBeyondViewport": true, "clip": clip});
        (params, Some(wide))
    } else {
        (json!({"format": "png", "optimizeForSpeed": true}), None)
    };
    let captured = connection.call("Page.captureScreenshot", params, session)?;
    let png = decode(&captured, "Page.captureScreenshot", "screenshot")?;
    Ok((png, width))
}

/// The bytes of the base64 `data` in the reply to `method`, a capture of `what`.
pub(crate) fn decode(reply: &Value, method: &str, what: &str) -> Result<Vec<u8>> {
    let data = STANDARD.decode(field(reply, "/data", method)?);
    data.map_err(|error| Error::new(ErrorKind::Protocol, format!("{what}: {error}")))
}
