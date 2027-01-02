//! Reading one page in a browser context: its status, document, final address and any bot
//! challenge on it, and the context's cookies and localStorage when asked.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browser::caps::too_large;
use crate::browser::context::BrowserContext;
use crate::browser::emulate;
use crate::browser::navigate;
use crate::browser::tab::Attached;
use crate::capped::{Capped, Killed};
use crate::cdp::Connection;
use crate::cdp::text;
use crate::error::Result;
use crate::error::deadline_after;
use crate::net::challenge::{self, Challenge};
use crate::state::{Origin, State};

mod look;
mod requests;
mod settle;
mod shot;
#[cfg(test)]
mod tests;

use look::Look;
pub(crate) use requests::Requests;
pub(crate) use settle::{THIN, has_timer};
use shot::{Shot, Wanted, origin};

/// How long a read waits for the load event once the document is parsed.
const LOAD_AFTER_PARSED: Duration = Duration::from_secs(1);

/// How far a page loads before a read takes it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Until {
    /// Once the document is parsed, waits up to a second more for its load event, then while data
    /// or scripts it asked its own site for are still out, or came a moment ago, and never past 3
    /// seconds after it was parsed.
    ///
    /// A page that asks for nothing more is taken at once, and one that holds little text and runs
    /// scripts gets up to 4 seconds to fill in.
    #[default]
    Load,
    /// Takes the page as soon as the document is parsed, deferred scripts included, and waits
    /// longer only when its body holds almost no text outside scripts and styles, or it may be a
    /// bot challenge.
    ///
    /// Faster, at a price: content a script adds later can be missed, such as a list fetched into a
    /// page that already shows its heading and menu.
    Parsed,
}

/// A page a read loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Loaded {
    /// The HTTP status the document came with, or 0 when no response came, as for `data:`.
    pub status: u16,
    /// The address the tab shows once the read ends, after redirects.
    pub url: String,
    /// The content type the document came with, without parameters, such as `text/html` or
    /// `application/pdf`: tells a file, whose `html` is only Chromium's viewer, from a page.
    pub content_type: String,
    /// The headers the document came with, names in lower case, a repeated one joined by a line
    /// break. Empty when none are known, as after a bot challenge cleared or a script moved on.
    pub headers: Vec<(String, String)>,
    /// The document as HTML, `document.documentElement.outerHTML`. Empty for an HTTP error
    /// that came without a body.
    pub html: String,
    /// The bot challenge the page showed, if any, and whether it cleared by itself.
    pub challenge: Option<Challenge>,
}

impl BrowserContext<'_> {
    /// Loads `url` in a new tab of this context and reads it, all within `deadline`. The tab stays
    /// open until the next read or until the context drops.
    ///
    /// A bot challenge that can clear by itself is waited on for the context's challenge wait, then
    /// reported, never failed on.
    ///
    /// # Errors
    /// Returns an error if the page fails to load in time, its renderer passes the memory cap, or
    /// the browser is gone.
    pub fn read(&self, url: &str, deadline: Duration) -> Result<Loaded> {
        self.read_with(url, deadline, false)
            .map(|(loaded, _)| loaded)
    }

    /// [`BrowserContext::read`], with the context's cookies and the page's localStorage when
    /// `state`, read in the same round trip as the page.
    pub(crate) fn read_with(
        &self,
        url: &str,
        deadline: Duration,
        state: bool,
    ) -> Result<(Loaded, Option<State>)> {
        self.read_until(url, deadline, (state, Until::Load))
    }

    pub(crate) fn read_until(
        &self,
        url: &str,
        deadline: Duration,
        (state, until): (bool, Until),
    ) -> Result<(Loaded, Option<State>)> {
        let wanted = Wanted { state, until };
        let ends = deadline_after(deadline)?;
        let mut connection = self.browser.connection.clone();
        let began = Instant::now();
        let killed = Killed::default();
        let watch = Capped::start((self.browser.group, None), self.browser.memory, &killed);
        let spending = connection.spending(ends);
        if let Some((last, watching)) = self.last.take() {
            let close = json!({"targetId": last.id});
            let closing = |on: &mut Connection| on.cleanup("Target.closeTarget", close, None);
            let closing = |on: &mut Connection| closing(on).map(drop);
            emulate::close(&mut connection, (&last, watching), closing).ok();
        }
        connection.doing(format!("loading {url}"));
        let loaded = self.ready().and_then(|ready| {
            let watching = self.emulation.watch(&connection, &ready.attached);
            let loaded = self.load(&ready.attached, url, (ends, wanted));
            connection.guard(None);
            self.last.replace(Some((ready.tab, watching)));
            loaded
        });
        drop((spending, watch));
        loaded.map_err(|failure| killed.explain(failure, began))
    }

    fn load(
        &self,
        attached: &Attached,
        url: &str,
        (ends, wanted): (Instant, Wanted),
    ) -> Result<(Loaded, Option<State>)> {
        let connection = &mut self.browser.connection.clone();
        connection.guard(Some(&attached.session));
        let full = wanted.until == Until::Load;
        let requests = Requests::watch(connection, attached, full);
        let load_for = if full {
            LOAD_AFTER_PARSED
        } else {
            Duration::ZERO
        };
        let began = Instant::now();
        let navigated = navigate::navigate(connection, attached, url, Some(load_for))
            .map_err(|error| self.refusals().explain(error, url, began))?;
        connection.doing(format!("reading {url}"));
        let response = navigated.response.clone();
        if let Some(response) = response.as_ref().filter(|_| navigated.bodiless) {
            return self.bodiless(response, wanted);
        }
        let mut look = Look {
            context: self,
            connection,
            attached,
            requests,
            ends,
            wanted,
            resting: None,
        };
        let (
            Shot {
                html,
                address,
                stored,
                status,
                content_type,
                bytes,
                ..
            },
            cookies,
            challenge,
        ) = look.taken(navigated)?;
        let moved = challenge.is_some() || look.requests.moved_to().is_some();
        let came = Came::of(response.as_ref().filter(|_| !moved || status == 0));
        let caps = &self.browser.caps;
        if bytes > as_u64(caps.html) {
            return Err(too_large("the page's HTML", bytes, caps.html));
        }
        let origins: Vec<Origin> = stored
            .map(|stored| origin(stored, caps.storage))
            .transpose()?
            .into_iter()
            .flatten()
            .collect();
        let saved = cookies.map(|cookies| State { cookies, origins });
        let loaded = Loaded {
            status: came.status.unwrap_or(status),
            url: address,
            content_type: came.content_type.unwrap_or(content_type),
            headers: came.headers,
            html,
            challenge,
        };
        Ok((loaded, saved))
    }

    /// The read of an HTTP error that came without a body: no HTML, as the tab shows Chromium's own
    /// error page.
    fn bodiless(&self, response: &Value, wanted: Wanted) -> Result<(Loaded, Option<State>)> {
        let came = Came::of(Some(response));
        let loaded = Loaded {
            status: came.status.unwrap_or_default(),
            url: text(response, "/url").unwrap_or_default().to_owned(),
            content_type: came.content_type.unwrap_or_default(),
            headers: came.headers,
            html: String::new(),
            challenge: challenge::refused(response),
        };
        Ok((loaded, wanted.state.then(|| self.state()).transpose()?))
    }
}

pub(crate) struct Came {
    pub(crate) status: Option<u16>,
    pub(crate) content_type: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
}

impl Came {
    pub(crate) fn of(response: Option<&Value>) -> Self {
        let status = response.and_then(|response| response.get("status")?.as_u64());
        let kind = response.and_then(|response| text(response, "/mimeType"));
        Self {
            status: status.and_then(|status| u16::try_from(status).ok()),
            content_type: kind.filter(|kind| !kind.is_empty()).map(str::to_owned),
            headers: response
                .and_then(|response| response.get("headers")?.as_object())
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| {
                    Some((name.to_ascii_lowercase(), value.as_str()?.to_owned()))
                })
                .collect(),
        }
    }
}

fn as_u64(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}
