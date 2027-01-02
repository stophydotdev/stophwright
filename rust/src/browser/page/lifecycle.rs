//! Opening a page and closing it: its tab, its context when it made one, and the setup that
//! goes to the tab in one round trip.

use super::Page;
use crate::browser::blank::Ready;
use crate::browser::context::{self, BrowserContext};
use crate::browser::emulate::{self, Emulation, Shown};
use crate::browser::{Browser, tab};
use crate::cdp::Connection;
use crate::error::Result;
use crate::net::proxy::guard::Refusals;

/// What a page closes when it drops.
pub(super) enum Closes {
    /// Its tab, in a context that lives on.
    Tab,
    /// The context it made for itself, which takes the tab with it.
    OwnContext(String),
    /// Nothing: its owner disposes the context right after.
    Nothing,
}

impl Browser {
    /// Opens a blank tab in a context of its own, with its own cookies, storage and cache.
    ///
    /// Dropping the page asks the browser to close the context and returns: nothing can use it from
    /// then on, and it is gone before the next page opens.
    ///
    /// # Errors
    /// Returns an error if the browser cannot make the context, or open or attach to a tab.
    pub fn new_page(&self) -> Result<Page<'_>> {
        let mut connection = self.connection.clone();
        let id = context::create(&mut connection, (None, None))?;
        let emulation = Emulation::new(&self.stock, &id, &Shown::default());
        match Ready::open(&mut connection, &id, &emulation) {
            Ok(ready) => {
                let mut page = Page::on(self, ready, Closes::OwnContext(id));
                page.watching = emulation.watch(&connection, &page.attached);
                Ok(page)
            }
            Err(failure) => {
                context::dispose_later(&mut connection, &id);
                Err(failure)
            }
        }
    }
}

impl BrowserContext<'_> {
    /// Opens a blank tab in this context, sharing its cookies, storage and proxy, with its
    /// time zone and language in the tab and every frame and worker it starts.
    ///
    /// # Errors
    /// Returns an error if the browser cannot open or attach to a tab.
    pub fn new_page(&self) -> Result<Page<'_>> {
        let mut page = Page::on(self.browser, self.ready()?, Closes::Tab);
        let connection = &self.browser.connection;
        page.refusals = self.refusals();
        page.watching = self.emulation.watch(connection, &page.attached);
        Ok(page)
    }
}

impl<'a> Page<'a> {
    fn on(browser: &'a Browser, ready: Ready, closes: Closes) -> Self {
        Self {
            browser,
            tab: ready.tab,
            attached: ready.attached,
            closes,
            fresh: true,
            web_only: false,
            watching: None,
            response: None,
            requests: None,
            refusals: Refusals::default(),
        }
    }
}

impl Page<'_> {
    /// Leaves the tab to close with its context, which the caller disposes right after.
    pub(crate) fn close_with_context(&mut self) {
        self.closes = Closes::Nothing;
    }
}

impl Drop for Page<'_> {
    fn drop(&mut self) {
        drop(self.requests.take());
        let mut connection = self.browser.connection.clone();
        connection.unguard(&self.attached.session);
        match &self.closes {
            Closes::Tab => {
                let leaving = (&self.tab, self.watching.take());
                let closing = |on: &mut Connection| tab::close(on, &self.tab);
                emulate::close(&mut connection, leaving, closing).ok();
            }
            Closes::OwnContext(id) => context::dispose_later(&mut connection, id),
            Closes::Nothing => (),
        }
    }
}
