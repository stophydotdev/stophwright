//! A context made ahead of the read that uses it: its first tab opened and set up, then given
//! up by the thread that made it for the one that reads.

use std::cell::RefCell;
use std::time::Duration;

use super::BrowserContext;
use crate::browser::Browser;
use crate::browser::blank::Ready;
use crate::browser::emulate::Emulation;
use crate::cdp::Connection;
use crate::error::Result;
use crate::net::proxy::Local;

/// A context apart from the browser's handle, for another thread to carry on with. Dropping
/// it closes nothing: the context goes with the connection it was made on.
pub(crate) struct Made {
    id: String,
    emulation: Emulation,
    challenge_wait: Duration,
    ready: Option<Ready>,
    relay: Option<Local>,
}

impl Made {
    /// The context on `browser`, whose connection must be the one it was made on.
    pub(crate) fn on(self, browser: &Browser) -> BrowserContext<'_> {
        BrowserContext {
            browser,
            id: self.id,
            emulation: self.emulation,
            challenge_wait: self.challenge_wait,
            last: RefCell::new(None),
            ready: RefCell::new(self.ready),
            relay: self.relay,
        }
    }

    pub(crate) fn answers(&self, connection: &mut Connection, limit: Duration) -> bool {
        (self.ready.as_ref()).is_some_and(|ready| ready.answers(connection, limit))
    }
}

impl BrowserContext<'_> {
    /// The tab [`BrowserContext::prepare`] opened ahead, or a new one.
    pub(crate) fn ready(&self) -> Result<Ready> {
        if let Some(ready) = self.ready.take() {
            return Ok(ready);
        }
        let mut connection = self.browser.connection.clone();
        Ready::open(&mut connection, &self.id, &self.emulation)
    }

    /// Opens the context's first tab now, for its first page or read to take.
    pub(crate) fn prepare(&self) -> Result<()> {
        let ready = self.ready()?;
        self.ready.replace(Some(ready));
        Ok(())
    }

    pub(crate) fn leave(mut self) -> Made {
        Made {
            id: std::mem::take(&mut self.id),
            emulation: std::mem::take(&mut self.emulation),
            challenge_wait: self.challenge_wait,
            ready: self.ready.take(),
            relay: self.relay.take(),
        }
    }
}
