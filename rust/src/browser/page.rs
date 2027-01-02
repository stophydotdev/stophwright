//! A page as the library hands it out: a tab in a browser context, never in the browser's
//! default context, whose cookies and storage every other caller would share.

mod act;
mod lifecycle;
mod settle;
mod typing;

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::browser::caps::too_large;
use crate::browser::emulate::Watching;
use crate::browser::page::lifecycle::Closes;
use crate::browser::{Browser, navigate, tab};
use crate::cdp::Event;
use crate::cdp::read::{self, SIZE};
use crate::error::{Error, ErrorKind, Result};
use crate::net::challenge::{self, Challenge};
use crate::net::proxy::guard::Refusals;
use crate::pool::loadable;
use crate::read::{Came, Requests};

/// How often a look starts again when the page moves on first.
const TRIES: usize = 10;

/// A tab in a browser context. Dropping it closes the tab, or the context when the page
/// made its own.
pub struct Page<'a> {
    pub(crate) browser: &'a Browser,
    pub(super) tab: tab::Tab,
    attached: tab::Attached,
    closes: Closes,
    /// Whether its tab's events are on already, as before the first navigation.
    fresh: bool,
    /// Whether [`Page::goto`] takes only `http` and `https` addresses.
    pub(crate) web_only: bool,
    /// Sets the context's time zone and language in each frame and worker the tab starts.
    watching: Option<Watching>,
    /// The response of the last [`Page::goto`], for the first [`Page::challenge`] after it.
    response: Option<Value>,
    /// What the page asks for since the last [`Page::goto`], for [`Page::settle`].
    requests: Option<Requests>,
    refusals: Refusals,
}

/// What a server answered a [`Page::goto`] with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Response {
    /// The HTTP status, or 0 when no response came, as for `data:` or when a script moved the
    /// page on.
    pub status: u16,
    /// The content type without parameters, such as `text/html`, or empty without a response.
    pub content_type: String,
}

impl Page<'_> {
    /// Fails every wait on this page's connection at once when its renderer crashes or its
    /// tab closes. A connection guards one tab at a time.
    pub(crate) fn guard(&self) {
        let mut connection = self.browser.connection.clone();
        connection.guard(Some(&self.attached.session));
    }

    /// The tab's id, its `targetId` in DevTools, for another client of the same browser.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.tab.id
    }

    /// The `DevTools` address of the browser this page runs in, as [`Browser::cdp_url`] gives it.
    /// With [`Page::id`], it lets another client drive a page that a [`crate::Pool`] lent.
    #[must_use]
    pub fn cdp_url(&self) -> &str {
        self.browser.cdp_url()
    }

    /// Navigates to a URL and waits for the document to load. An HTTP error is not a failure:
    /// its status is in what this returns.
    ///
    /// # Errors
    /// Returns an error if navigation fails or times out.
    pub fn goto(&mut self, url: &str) -> Result<Response> {
        loadable(url, self.web_only)?;
        self.doing(format!("loading {url}"));
        let began = Instant::now();
        let mut connection = self.browser.connection.clone();
        let stale = |event: &Event| navigate::is_document(event, &self.attached);
        while connection
            .wait_for(stale, Duration::ZERO, "an earlier page")
            .is_ok()
        {}
        let watched = Requests::watch(&connection, &self.attached, true);
        self.requests = Some(watched);
        let went = if std::mem::take(&mut self.fresh) {
            navigate::navigate(&mut connection, &self.attached, url, None)
                .map(|navigated| navigated.response)
        } else {
            navigate::goto(&mut connection, &self.attached, url)
        };
        self.response = went.map_err(|error| self.refusals.explain(error, url, began))?;
        let Came {
            status,
            content_type,
        } = Came::of(self.response.as_ref());
        Ok(Response {
            status: status.unwrap_or(0),
            content_type: content_type.unwrap_or_default(),
        })
    }

    /// The bot challenge the page shows, if any, once it had up to `wait` to clear by itself.
    /// One that cannot, as a block or a captcha, is not waited on.
    ///
    /// # Errors
    /// Returns an error if the page cannot be read.
    pub fn challenge(&mut self, wait: Duration) -> Result<Option<Challenge>> {
        let mut connection = self.browser.connection.clone();
        let response = self.response.take();
        self.doing("looking for a bot challenge");
        let landed = challenge::landed(&mut connection, &self.attached, response, wait)?;
        Ok(landed.map(|(challenge, _)| challenge))
    }

    /// The document as HTML, as rendered now, at most [`crate::Caps::html`] characters.
    ///
    /// # Errors
    /// Returns `too_large` past the cap, or an error if the document cannot be read.
    pub fn html(&self) -> Result<String> {
        let read = "document.documentElement ? document.documentElement.outerHTML : ''";
        self.capped("the page's HTML", read, self.browser.caps.html)
    }

    /// The address the page shows now, after any redirect.
    ///
    /// # Errors
    /// Returns an error if the document cannot be read.
    pub fn url(&self) -> Result<String> {
        self.capped(
            "the page's address",
            "location.href",
            self.browser.caps.html,
        )
    }

    /// Returns the current document title.
    ///
    /// # Errors
    /// Returns an error if the document cannot be read.
    pub fn title(&self) -> Result<String> {
        self.capped("the page's title", "document.title", 4096)
    }

    /// Reads the visible body text, at most [`crate::Caps::text`] characters of it.
    ///
    /// # Errors
    /// Returns `too_large` past the cap, or an error if the document cannot be read.
    pub fn text(&self) -> Result<String> {
        let cap = self.browser.caps.text;
        self.capped(
            "the page's text",
            "document.body ? document.body.innerText : ''",
            cap,
        )
    }

    /// Reads the string `expression` gives in an isolated world the page cannot change, and only
    /// when it takes at most `cap` bytes as DevTools sends it.
    fn capped(&self, what: &str, expression: &str, cap: usize) -> Result<String> {
        self.doing(format!("reading {what}"));
        let checked = format!(
            "(() => {{ {SIZE} const read = String({expression}); const bytes = size(read, {cap}); \
             return bytes > {cap} ? bytes : read; }})()"
        );
        let mut connection = self.browser.connection.clone();
        let tab = (self.attached.session.as_str(), self.attached.id.as_str());
        match read::isolated(&mut connection, tab, &checked)? {
            Value::String(read) => Ok(read),
            Value::Number(length) => Err(too_large(what, length.as_u64().unwrap_or(0), cap)),
            Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
                Err(Error::new(ErrorKind::Protocol, "expected document text"))
            }
        }
    }

    /// Evaluates a JavaScript expression in the page, awaiting a returned promise. A result
    /// past [`crate::Caps::message`] fails with `too_large`.
    ///
    /// # Errors
    /// Returns an error if the expression throws or the browser cannot return the result.
    pub fn evaluate(&self, expression: &str) -> Result<Value> {
        self.doing("running a script in the page");
        self.run(expression)
    }

    fn doing(&self, what: impl Into<String>) {
        self.browser.connection.doing(what);
    }

    /// [`Page::evaluate`], leaving what the caller said it is doing.
    fn run(&self, expression: &str) -> Result<Value> {
        let mut connection = self.browser.connection.clone();
        read::evaluate(&mut connection, &self.attached.session, expression)
    }

    /// Runs `script` for this crate, in a world of its own: the page can neither see it nor answer
    /// for it. It counts as the visitor's doing, as real input does. A document that is replaced
    /// before it runs only means another try.
    fn look(&self, script: &str) -> Result<Value> {
        let mut connection = self.browser.connection.clone();
        let tab = (self.attached.session.as_str(), self.attached.id.as_str());
        let mut looks = (0..TRIES).map(|_| read::by_visitor(&mut connection, tab, script));
        let ran = looks.find(|seen| !seen.as_ref().is_err_and(read::never_ran));
        ran.unwrap_or_else(|| read::by_visitor(&mut connection, tab, script))
    }

    /// Captures the whole page, past the viewport too, as PNG bytes, without the scrollbar and at the
    /// scale of [`Page::screenshot`]. A very long page can pass [`crate::Caps::message`] and fail
    /// with `too_large`.
    ///
    /// # Errors
    /// Returns an error if the browser cannot capture the page.
    pub fn screenshot_full(&self) -> Result<Vec<u8>> {
        self.doing("taking a screenshot");
        let mut connection = self.browser.connection.clone();
        navigate::screenshot(&mut connection, &self.attached, true).map(|(png, _)| png)
    }

    /// Captures the viewport as PNG bytes.
    ///
    /// # Errors
    /// Returns an error if the browser cannot capture the viewport.
    pub fn screenshot(&self) -> Result<Vec<u8>> {
        self.doing("taking a screenshot");
        let mut connection = self.browser.connection.clone();
        navigate::screenshot(&mut connection, &self.attached, false).map(|(png, _)| png)
    }
}

#[cfg(test)]
mod tests;
