//! Opening an address in a tab, and what came of it.

use std::time::Duration;

use serde_json::{Value, json};

use super::newest::Newest;
use super::{arrive, came_within, is_document, patience};
use crate::browser::tab::Attached;
use crate::cdp::{Connection, Event, text};
use crate::error::{Error, ErrorKind, Result};

/// What Chromium says of an HTTP error that came without a body, in place of which it shows
/// an error page of its own.
const NO_BODY: &str = "net::ERR_HTTP_RESPONSE_CODE_FAILURE";

#[derive(Default)]
pub(crate) struct Navigated {
    /// The response the document came in, as `Network.Response`, when one came; `None` too for
    /// a document the page moved on to by itself.
    pub response: Option<Value>,
    /// The document's loader, which names its later lifecycle events; `None` when the move
    /// made no new document.
    pub loader: Option<String>,
    /// Whether its load event came, so nothing waits for it again.
    pub loaded: bool,
    /// Whether the response is an HTTP error without a body, so the tab shows Chromium's own
    /// error page and nothing of the site's.
    pub bodiless: bool,
}

/// [`super::goto`] in a tab whose lifecycle and response events are already on.
///
/// With `load_for`, waits for the document's `DOMContentLoaded`, then for its load event up to
/// `load_for` more: a page that is readable once parsed need not wait out its slowest image. When a
/// script moves the page on before that, waits for the document it moved on to instead.
pub(crate) fn navigate(
    connection: &mut Connection,
    tab: &Attached,
    url: &str,
    load_for: Option<Duration>,
) -> Result<Navigated> {
    let method = "Page.navigate";
    let sent = connection.send(method, json!({"url": url}), Some(&tab.session))?;
    let navigated = connection.reply(sent, method, patience(connection))?;
    if let Some(error) = text(&navigated, "/errorText").filter(|error| !error.is_empty()) {
        return failed(connection, tab, (url, error), load_for.is_some());
    }
    let Some(loader) = text(&navigated, "/loaderId") else {
        return Ok(Navigated::default());
    };
    let what = format!("load {url}");
    let newest = Newest::since(tab, loader);
    let first = load_for.map_or("load", |_| "DOMContentLoaded");
    let response = arrive(connection, tab, newest.reached(first), &what)?;
    let load_came = match load_for {
        Some(within) => came_within(connection, newest.reached("load"), within, "load")?,
        None => true,
    };
    let last = newest.loader();
    Ok(Navigated {
        response: response.filter(|_| last == loader),
        loader: Some(last),
        loaded: load_came,
        bodiless: false,
    })
}

/// What a navigation Chromium gave up on with `error` came to: with `bodiless`, the response
/// of an HTTP error without a body, else a failure, which names that response's status.
fn failed(
    connection: &mut Connection,
    tab: &Attached,
    (url, error): (&str, &str),
    bodiless: bool,
) -> Result<Navigated> {
    let document = |event: &Event| is_document(event, tab);
    let mut response = None;
    while let Ok(event) = connection.wait_for(document, Duration::ZERO, "a response") {
        response = event.params.get("response").cloned();
    }
    let response = response.filter(|_| error == NO_BODY);
    if bodiless && response.is_some() {
        return Ok(Navigated {
            response,
            bodiless: true,
            ..Navigated::default()
        });
    }
    let status = response
        .as_ref()
        .and_then(|response| response.get("status"));
    let status = status.map_or_else(String::new, |status| format!(" (HTTP {status}, no body)"));
    let message = format!("{url}: {error}{status}");
    Err(Error::new(ErrorKind::Navigation, message))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::patience;
    use crate::cdp::Connection;

    #[test]
    fn a_navigation_may_take_what_the_deadline_leaves_and_half_a_minute_without_one() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("ws://{}/", listener.local_addr().unwrap());
        let accepted =
            std::thread::spawn(move || tungstenite::accept(listener.accept().unwrap().0).unwrap());
        let soon = Instant::now() + Duration::from_secs(5);
        let connection = Connection::open_until(&address, soon).unwrap();
        let _browser = accepted.join().unwrap();
        assert_eq!(patience(&connection), Duration::from_secs(30));
        let _spending = connection.spending(Instant::now() + Duration::from_secs(90));
        assert!(patience(&connection) > Duration::from_secs(80));
    }
}
