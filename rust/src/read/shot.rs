//! What one look at a page carries out of it: its HTML, title, address and localStorage, read
//! in an isolated world, with the context's cookies when asked.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::Until;
use super::requests::Requests;
use super::settle::THIN;
use crate::browser::Caps;
use crate::browser::caps::too_large;
use crate::browser::context::BrowserContext;
use crate::browser::tab::Attached;
use crate::cdp::Connection;
use crate::cdp::read::{READ_WORLD, SIZE, moved_on, world};
use crate::error::{Error, ErrorKind, Result};
use crate::net::challenge;
use crate::state::{Item, Origin, cookies};

/// JavaScript that defines `text()`: how many characters of text a person can see in the body,
/// counted only up to [`THIN`].
///
/// Scripts, styles, layout spaces, hidden elements and text clipped away for screen readers do not
/// count: an app that is still empty holds those too. A document still being parsed, as one the
/// page moved on to, counts as holding none yet.
pub(super) fn text_length() -> String {
    format!("const MOST = {THIN}; {}", include_str!("text.js"))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Wanted {
    /// Whether to read the context's cookies and the page's localStorage too.
    pub(super) state: bool,
    pub(super) until: Until,
}

pub(super) type Shoot = (Shot, Option<Vec<cookies::Cookie>>);

#[derive(Deserialize)]
pub(super) struct Shot {
    /// Empty when it passes the read's cap: it stays in the page then.
    pub(super) html: String,
    pub(super) title: String,
    pub(super) address: String,
    /// With `state`, a web page's origin and localStorage.
    pub(super) stored: Option<(String, Stored)>,
    /// The status its document came with, 0 when unknown.
    pub(super) status: u16,
    pub(super) content_type: String,
    pub(super) length: u64,
    pub(super) bytes: u64,
    /// Whether it holds an element that alone gives a challenge away.
    pub(super) gated: bool,
}

/// A page's localStorage as read, or why reading it threw, so a store that could not be read
/// is never taken for an empty one.
#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Stored {
    Items(Vec<(String, String)>),
    Failed(String),
    /// How many characters it holds, past the read's cap, so it stayed in the page.
    TooLarge(u64),
}

#[derive(Deserialize)]
struct Evaluated {
    result: Option<Remote>,
    #[serde(rename = "exceptionDetails")]
    thrown: Option<IgnoredAny>,
}

impl Evaluated {
    fn shot(self) -> Result<Shot> {
        let value = self.result.and_then(|result| result.value);
        let value = value.filter(|_| self.thrown.is_none());
        value.ok_or_else(|| Error::new(ErrorKind::Protocol, "the page has no document"))
    }
}

#[derive(Deserialize)]
struct Remote {
    value: Option<Shot>,
}

/// How long a page that keeps moving on may cut looks at it short, and the pause before the next
/// look.
const CUT_SHORT: (Duration, Duration) = (Duration::from_secs(4), Duration::from_millis(20));

impl BrowserContext<'_> {
    /// Reads the page, and with `state` the context's cookies, asked for at the same time. Looks
    /// again when the page moved on in the middle, for [`CUT_SHORT`] at most, and that long again
    /// at each new address.
    pub(super) fn shoot(
        &self,
        connection: &mut Connection,
        tab: &Attached,
        (wanted, requests, ends): (Wanted, &Requests, Instant),
    ) -> Result<Shoot> {
        let (limit, every) = CUT_SHORT;
        let began = Instant::now();
        let left = || requests.patience(limit, (began, ends));
        let mut shot = self.shoot_once(connection, tab, wanted);
        while shot.as_ref().is_err_and(moved_on) && !left().is_zero() {
            std::thread::sleep(every.min(left()));
            shot = self.shoot_once(connection, tab, wanted);
        }
        shot
    }

    fn shoot_once(
        &self,
        connection: &mut Connection,
        tab: &Attached,
        Wanted { state, .. }: Wanted,
    ) -> Result<Shoot> {
        let Caps { html, storage, .. } = self.browser.caps;
        let text = text_length();
        let gates = Value::from(challenge::gates());
        let expression = format!(
            "(() => {{ {SIZE} {text} let stored = null; if ({state} && /^https?:$/.test(location.protocol)) \
             {{ try {{ let items = Object.entries(localStorage); let held = 0; \
             for (const [k, v] of items) held += size(k, {storage}) + size(v, {storage}) + 6; \
             stored = [location.origin, held > {storage} ? held : items]; }} catch (e) \
             {{ stored = [location.origin, String(e)]; }} }} const root = \
             document.documentElement; const loaded = performance.getEntriesByType('navigation')[0]; \
             const html = root ? root.outerHTML : ''; \
             const bytes = html.length * 6 > {html} ? size(html, {html}) : html.length; \
             return {{html: bytes > {html} ? '' : html, title: document.title.slice(0, 4096), \
             address: location.href, stored, status: (loaded && loaded.responseStatus) || 0, \
             content_type: document.contentType, length: text(), bytes, \
             gated: document.querySelector({gates}) !== null}}; }})()"
        );
        let session = Some(tab.session.as_str());
        let context = world(connection, (&tab.session, &tab.id), READ_WORLD)?;
        let evaluate =
            json!({"expression": expression, "contextId": context, "returnByValue": true});
        if !state {
            let evaluated: Evaluated = connection.call_as("Runtime.evaluate", evaluate, session)?;
            return Ok((evaluated.shot()?, None));
        }
        let cookies = json!({"browserContextId": self.id});
        let [evaluated, cookies] = connection.together_at([
            ("Runtime.evaluate", evaluate, session),
            ("Storage.getCookies", cookies, None),
        ])?;
        let evaluated: Evaluated = serde_json::from_value(evaluated?).map_err(|error| {
            Error::new(ErrorKind::Protocol, format!("Runtime.evaluate: {error}"))
        })?;
        Ok((evaluated.shot()?, Some(cookies::parse(cookies?)?)))
    }
}

/// The localStorage of a web origin, if it has any. A read of it that threw fails, lest a session
/// parked from the read lose what the store held.
pub(super) fn origin((origin, stored): (String, Stored), cap: usize) -> Result<Option<Origin>> {
    let items = match stored {
        Stored::Items(items) => items,
        Stored::Failed(why) => {
            let message = format!("could not read the localStorage of {origin}: {why}");
            return Err(Error::new(ErrorKind::Protocol, message));
        }
        Stored::TooLarge(length) => {
            return Err(too_large(
                &format!("the localStorage of {origin}"),
                length,
                cap,
            ));
        }
    };
    let items: Vec<Item> = items
        .into_iter()
        .map(|(name, value)| Item { name, value })
        .collect();
    Ok((!items.is_empty()).then_some(Origin { origin, items }))
}
