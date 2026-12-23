//! Closing a browser context: at once and counted, or left to the browser, which then has it
//! gone before anything asked of it later.

use std::time::Duration;

use serde_json::json;

use super::BrowserContext;
use crate::cdp::Connection;
use crate::error::Result;
use crate::net::proxy::{Bytes, Local};

/// How long [`BrowserContext::close`] waits for the proxy's connections to end.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// How long closing a context waits for the browser to answer.
pub(crate) const DISPOSE_TIMEOUT: Duration = Duration::from_secs(2);

impl BrowserContext<'_> {
    /// Closes the context and returns every byte its proxy carried, counted once its
    /// connections ended: a page keeps loading and sending after a read returns, and the
    /// proxy bills that too. It waits at most `CLOSE_GRACE`, and no longer than the time the
    /// connection's deadline has left, so a read's deadline bounds its cleanup. With no proxy
    /// and nothing to count it waits for nothing, as dropping the context does.
    #[must_use]
    pub fn close(mut self) -> Bytes {
        let mut connection = self.browser.connection.clone();
        if self.relay.is_none() {
            return Bytes::default();
        }
        dispose(&mut connection, &self.id).ok();
        self.id.clear();
        let grace = connection
            .time_left()
            .map_or(CLOSE_GRACE, |left| left.min(CLOSE_GRACE));
        let relay = self.relay.take();
        relay.map_or_default(|relay| relay.finish(grace))
    }

    /// Closes the context without waiting for the browser to say so, and returns the relay
    /// its connections go through, to drop once [`Connection::closed`] says the context went.
    pub(crate) fn close_later(mut self) -> Option<Local> {
        self.dispose_later();
        self.relay.take()
    }

    fn dispose_later(&mut self) {
        let id = std::mem::take(&mut self.id);
        if !id.is_empty() {
            dispose_later(&mut self.browser.connection.clone(), &id);
        }
    }
}

impl Drop for BrowserContext<'_> {
    /// Asks the browser to close the context, which it does before anything asked of it
    /// later. With a relay, waits until it did: the relay must outlive the context's sockets.
    fn drop(&mut self) {
        self.dispose_later();
        if self.relay.is_some() {
            self.browser.connection.clone().closed(DISPOSE_TIMEOUT);
        }
        self.relay.take();
    }
}

/// Closes the browser context `id`, waiting at most [`DISPOSE_TIMEOUT`] for the browser to say so.
///
/// A hung browser must not hold the read that ends, and a context made for this connection goes
/// with it anyway.
pub(crate) fn dispose(connection: &mut Connection, id: &str) -> Result<()> {
    let method = "Target.disposeBrowserContext";
    let sent = connection.cleanup(method, json!({"browserContextId": id}), None)?;
    let left = connection.time_left();
    let wait = left.map_or(DISPOSE_TIMEOUT, |left| left.min(DISPOSE_TIMEOUT));
    connection.reply(sent, method, wait)?;
    Ok(())
}

/// [`dispose`] without the wait; [`Connection::closed`] says when it is done. A connection that
/// could not take the command is shut, and a context made for it goes with it.
pub(crate) fn dispose_later(connection: &mut Connection, id: &str) {
    let method = "Target.disposeBrowserContext";
    let params = json!({"browserContextId": id});
    connection.close_later(method, params).ok();
}
